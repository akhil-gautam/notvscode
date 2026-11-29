//! Per-language editor data copied from the bundle's `language-configuration.json` files
//! (VS Code 1.143.0): auto-closing and surrounding pairs, brackets, fold rows.
use nv_editor::folding::{FOLD_LANGUAGES, FoldLanguage};
use nv_editor::language_config::{AutoClosingPair, bracket_config};

fn pair(lang: &str, open: &str) -> AutoClosingPair {
    *bracket_config(lang)
        .auto_closing_pairs
        .iter()
        .find(|p| p.open == open)
        .unwrap_or_else(|| panic!("{lang}: no pair {open}"))
}

fn fold_row(id: &str) -> &'static FoldLanguage {
    FOLD_LANGUAGES
        .iter()
        .find(|l| l.id == id)
        .unwrap_or_else(|| panic!("no fold row {id}"))
}

fn assert_fold_row(
    id: &str,
    off_side: bool,
    markers: Option<(&str, &str)>,
    block_comment_start: Option<&str>,
) {
    let row = fold_row(id);
    assert_eq!(row.off_side, off_side, "{id}");
    assert_eq!(row.markers, markers, "{id}");
    assert_eq!(row.block_comment_start, block_comment_start, "{id}");
}

#[test]
fn html_config_matches_the_bundle() {
    let c = bracket_config("html");
    assert_eq!(c.colorized, Some(&[][..]));
    assert_eq!(c.surround_close('<'), Some('>'));
    let comment = pair("html", "<!--");
    assert_eq!(comment.close, "-->");
    assert!(comment.not_in_string && comment.not_in_comment);
    assert!(c.single_char_pair('\'', '\''));
    assert!(!pair("html", "'").not_in_string, "HTML's quotes are plain");
    assert_eq!(c.brackets, &[("<!--", "-->"), ("{", "}"), ("(", ")")]);
}

#[test]
fn css_config_matches_the_bundle() {
    let c = bracket_config("css");
    assert_eq!(c.auto_closing_pairs.len(), 5);
    for p in c.auto_closing_pairs {
        assert!(p.not_in_string && p.not_in_comment, "{p:?}");
    }
    assert_eq!(c.surround_close('"'), Some('"'));
    assert_eq!(c.surround_close('<'), None);
    assert_eq!(c.colorized, None);
}

#[test]
fn html_and_css_fold_rows_match_the_bundle() {
    assert_fold_row(
        "html",
        false,
        Some((
            r"^\s*<!--\s*#region\b.*-->",
            r"^\s*<!--\s*#endregion\b.*-->",
        )),
        Some("<!--"),
    );
    assert_fold_row(
        "css",
        false,
        Some((
            r"^\s*\/\*\s*#region\b\s*(.*?)\s*\*\/",
            r"^\s*\/\*\s*#endregion\b.*\*\/",
        )),
        Some("/*"),
    );
}

/// The fold provider compiles `(start)|(?:end)` per row and drops a row that fails, so a
/// marker written in JS syntax that Rust rejects would silently fold nothing.
#[test]
fn every_fold_marker_compiles_and_matches_a_region_comment() {
    let samples = [
        ("html", "<!-- #region a -->", "<!-- #endregion -->"),
        ("css", "/* #region a */", "/* #endregion */"),
    ];
    for row in FOLD_LANGUAGES {
        let Some((start, end)) = row.markers else {
            continue;
        };
        let re = regex::Regex::new(&format!("({start})|(?:{end})"))
            .unwrap_or_else(|e| panic!("{}: {e}", row.id));
        if let Some((_, s, e)) = samples.iter().find(|(id, ..)| *id == row.id) {
            assert!(re.captures(s).is_some_and(|c| c.get(1).is_some()), "{s}");
            assert!(re.captures(e).is_some_and(|c| c.get(1).is_none()), "{e}");
        }
    }
}
