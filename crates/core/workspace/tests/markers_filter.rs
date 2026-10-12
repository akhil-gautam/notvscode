//! The Problems filter (`MarkersFilterOptions` and the tree's `Filter`).
use nv_settings::ExcludeValue;
use nv_workspace::markers_filter::{MarkerRef, MarkersFilter, Sev, Visibility};
use std::path::Path;

fn filter(text: &str) -> MarkersFilter {
    MarkersFilter::parse(text, &[], None, true, true, true)
}

fn marker<'a>(severity: Sev, message: &'a str) -> MarkerRef<'a> {
    MarkerRef {
        severity,
        message,
        source: None,
        code: None,
    }
}

fn shown(f: &MarkersFilter, m: &MarkerRef, parent: Visibility) -> bool {
    f.filter_marker(m, parent).shown()
}

#[test]
fn parse_extracts_sources_negation_and_globs() {
    let f = filter(r#"@source:ts !@source:"eslint" foo,!bar,.js"#);
    assert_eq!(f.include_sources(), ["ts"]);
    assert_eq!(f.exclude_sources(), ["eslint"]);
    assert_eq!(f.text(), "foo,!bar,.js");
    assert!(!f.negate());
    assert_eq!(
        f.include_globs(),
        ["**/foo/**", "**/foo", "**/*.js/**", "**/*.js"]
    );
    assert_eq!(f.exclude_globs(), ["**/bar/**", "**/bar"]);
    let f = filter("!foo");
    assert!(f.negate());
    assert_eq!(f.text(), "foo");
    // The `!` also makes the whole text one exclude glob (`!foo`).
    assert_eq!(f.exclude_globs(), ["**/foo/**", "**/foo"]);
}

#[test]
fn source_terms_are_case_insensitive_and_quoted_values_may_hold_spaces() {
    let f = filter(r#"@SOURCE:"My Linter" text"#);
    assert_eq!(f.include_sources(), ["my linter"]);
    assert_eq!(f.text(), "text");
    // An unclosed quote is part of the value.
    let f = filter(r#"@source:"abc"#);
    assert_eq!(f.include_sources(), [r#""abc"#]);
    assert_eq!(f.text(), "");
}

#[test]
fn source_filters_follow_the_bundle() {
    let both = filter("@source:ts !@source:ts");
    assert!(!both.matches_source(Some("TS")), "exclude beats include");
    let include = filter("@source:ts");
    assert!(include.matches_source(Some("TS")));
    assert!(!include.matches_source(Some("eslint")));
    assert!(!include.matches_source(None), "no source fails an include");
    let exclude = filter("!@source:ts");
    assert!(
        exclude.matches_source(None),
        "no source passes an exclude-only"
    );
    assert!(!exclude.matches_source(Some("ts")));
    assert!(filter("").matches_source(None));
}

#[test]
fn a_marker_is_shown_by_its_message_source_or_code() {
    let f = filter("unused");
    let mut m = marker(Sev::Error, "an unused variable");
    assert!(shown(&f, &m, Visibility::Recurse));
    let v = f.filter_marker(&m, Visibility::Recurse);
    assert_eq!(v.line_matches, vec![vec![3..9]]);
    m.message = "something else";
    assert!(!shown(&f, &m, Visibility::Recurse));
    m.source = Some("unused-lint");
    assert!(shown(&f, &m, Visibility::Recurse), "by its source");
    m.source = None;
    m.code = Some("unused_vars");
    assert!(shown(&f, &m, Visibility::Recurse), "by its code");
}

#[test]
fn a_file_name_match_shows_all_the_files_markers() {
    let f = filter("main");
    let v = f.filter_resource(Path::new("/w/src/main.rs"), "main.rs");
    assert_eq!(v.visibility, Visibility::Visible);
    assert_eq!(v.name_matches, vec![0..4]);
    let m = marker(Sev::Error, "nothing to do with it");
    assert!(shown(&f, &m, v.visibility));
    let other = f.filter_resource(Path::new("/w/src/lib.rs"), "lib.rs");
    assert_eq!(other.visibility, Visibility::Recurse);
    assert!(!shown(&f, &m, other.visibility));
}

#[test]
fn negation_flips_the_text_test_for_markers_of_files_that_did_not_match() {
    let f = filter("!unused");
    let with = marker(Sev::Error, "an unused variable");
    let without = marker(Sev::Error, "a type error");
    assert!(!shown(&f, &with, Visibility::Recurse));
    assert!(shown(&f, &without, Visibility::Recurse));
}

#[test]
fn severity_toggles_hide_markers_but_a_glob_include_shows_the_file() {
    let f = MarkersFilter::parse("src", &[], None, false, false, false);
    let v = f.filter_resource(Path::new("/w/src/a.rs"), "a.rs");
    assert_eq!(
        v.visibility,
        Visibility::Visible,
        "an include glob (`**/src/**`)"
    );
    assert!(
        !shown(&f, &marker(Sev::Error, "x"), v.visibility),
        "the toggles still decide each marker"
    );
    let f = MarkersFilter::parse("", &[], None, true, false, true);
    assert!(!shown(&f, &marker(Sev::Error, "x"), Visibility::Recurse));
    assert!(shown(&f, &marker(Sev::Warning, "x"), Visibility::Recurse));
    assert!(shown(&f, &marker(Sev::Info, "x"), Visibility::Recurse));
}

#[test]
fn the_excluded_resource_wins_over_the_included_one() {
    let exclude = vec![("**/node_modules".to_string(), ExcludeValue::Enabled(true))];
    let f = MarkersFilter::parse(
        "dep,!gen",
        &exclude,
        Some(Path::new("/w")),
        true,
        true,
        true,
    );
    // Hidden by `files.exclude` (and `/**` is added), though `dep` includes it.
    let v = f.filter_resource(Path::new("/w/node_modules/dep/a.js"), "a.js");
    assert_eq!(v.visibility, Visibility::Hidden);
    // Hidden by the `!gen` glob.
    let v = f.filter_resource(Path::new("/w/gen/dep/a.js"), "a.js");
    assert_eq!(v.visibility, Visibility::Hidden);
    let v = f.filter_resource(Path::new("/w/src/dep/a.js"), "a.js");
    assert_eq!(v.visibility, Visibility::Visible);
    // Without the setting's patterns (Show Excluded Files) it shows again.
    let f = MarkersFilter::parse("dep", &[], Some(Path::new("/w")), true, true, true);
    let v = f.filter_resource(Path::new("/w/node_modules/dep/a.js"), "a.js");
    assert_eq!(v.visibility, Visibility::Visible);
}

#[test]
fn message_wildcards_camel_case_and_substring() {
    let f = filter("er*or");
    assert!(shown(
        &f,
        &marker(Sev::Error, "an error"),
        Visibility::Recurse
    ));
    let f = filter("te");
    assert!(shown(
        &f,
        &marker(Sev::Error, "TypeError"),
        Visibility::Recurse
    ));
    let f = filter("rro");
    assert!(shown(
        &f,
        &marker(Sev::Error, "TypeError"),
        Visibility::Recurse
    ));
    let f = filter("ZZ");
    assert!(!shown(
        &f,
        &marker(Sev::Error, "TypeError"),
        Visibility::Recurse
    ));
    // Each line of the message is tried.
    let f = filter("second");
    let v = f.filter_marker(
        &marker(Sev::Error, "first\nthe second"),
        Visibility::Recurse,
    );
    assert!(v.shown());
    assert_eq!(v.line_matches, vec![vec![], vec![4..10]]);
}

#[test]
fn any_filter_text_works_without_panicking() {
    let long = "x".repeat(100_000);
    let commas = ",".repeat(10_000);
    let mut corpus: Vec<String> = [
        "",
        "!",
        "!!",
        "@source:",
        "@source:\"",
        "\"",
        ",",
        ",,!,",
        "*",
        "[",
        "(?i)",
        "\\",
        "é💥",
        "\0",
        "!@source:",
        "@source:,",
        "a,*,[",
        "**",
        "{",
        "a{b",
        "\u{130}@source:x",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    corpus.extend([long, commas]);
    for i in 0..40 {
        corpus.push(format!(
            "{}{}",
            "!@source:\"".repeat(i % 5),
            "*[({".repeat(i % 7)
        ));
    }
    let markers = [
        marker(Sev::Error, ""),
        marker(Sev::Warning, "multi\nline\r\nmessage"),
        marker(Sev::Info, "é💥 unicode"),
        MarkerRef {
            severity: Sev::Error,
            message: "m",
            source: Some("ts"),
            code: Some("2322"),
        },
        marker(Sev::Error, "x"),
    ];
    for text in &corpus {
        let f = MarkersFilter::parse(text, &[], Some(Path::new("/w")), true, true, true);
        let v = f.filter_resource(Path::new("/w/a/b.rs"), "b.rs");
        for m in &markers {
            let _ = f.filter_marker(m, v.visibility);
            let _ = f.filter_marker(m, Visibility::Recurse);
        }
    }
}
