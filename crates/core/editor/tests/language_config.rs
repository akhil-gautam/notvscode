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
        ("yaml", "# region a", "  #endregion"),
        ("dockercompose", "#region", "# endregion"),
        ("shellscript", "##region a", "# #endregion"),
        ("xml", "  <!-- #region a -->", "<!-- #endregion -->"),
        ("go", "//region a", "// #endregion"),
        ("java", "// <editor-fold desc=\"a\">", "// </editor-fold>"),
        ("c", "#pragma region a", "  #  pragma endregion"),
        ("cpp", "# pragma region", "#pragma endregion x"),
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

#[test]
fn yaml_config_is_off_side_with_plain_pairs() {
    for id in ["yaml", "dockercompose"] {
        let c = bracket_config(id);
        assert!(c.off_side, "{id}");
        assert_eq!(c.auto_closing_pairs.len(), 5, "{id}");
        for p in c.auto_closing_pairs {
            assert!(!p.not_in_string && !p.not_in_comment, "{id} {p:?}");
        }
        assert_eq!(c.surround_close('\''), Some('\''));
        assert_eq!(c.surround_close('<'), None);
        assert_eq!(c.brackets, &[("{", "}"), ("[", "]"), ("(", ")")]);
        assert_eq!(c.colorized, None);
    }
}

#[test]
fn shell_quotes_do_not_auto_close_inside_strings() {
    let c = bracket_config("shellscript");
    for q in ["\"", "'", "`"] {
        let p = pair("shellscript", q);
        assert_eq!(p.close, q);
        assert!(p.not_in_string && !p.not_in_comment, "{p:?}");
    }
    assert!(!pair("shellscript", "{").not_in_string);
    assert_eq!(c.surround_close('`'), Some('`'));
    assert!(!c.off_side);
}

#[test]
fn xml_config_matches_the_bundle() {
    let c = bracket_config("xml");
    assert_eq!(c.colorized, Some(&[][..]));
    assert_eq!(c.angle_parents, &["STag"]);
    assert_eq!(c.surround_close('<'), Some('>'));
    let comment = pair("xml", "<!--");
    assert_eq!(comment.close, "-->");
    assert!(comment.not_in_string && comment.not_in_comment);
    assert!(pair("xml", "\"").not_in_string && !pair("xml", "\"").not_in_comment);
    assert!(!pair("xml", "[").not_in_string, "`[` auto-closes plainly");
    assert_eq!(
        c.brackets,
        &[("<!--", "-->"), ("<", ">"), ("{", "}"), ("(", ")")]
    );
}

#[test]
fn yaml_shell_and_xml_fold_rows_match_the_bundle() {
    for id in ["yaml", "dockercompose"] {
        assert_fold_row(
            id,
            true,
            Some((r"^\s*#\s*region\b", r"^\s*#\s*endregion\b")),
            None,
        );
    }
    assert_fold_row(
        "shellscript",
        false,
        Some((r"^\s*#\s*#?region\b.*", r"^\s*#\s*#?endregion\b.*")),
        None,
    );
    assert_fold_row(
        "xml",
        false,
        Some((
            r"^\s*<!--\s*#region\b.*-->",
            r"^\s*<!--\s*#endregion\b.*-->",
        )),
        Some("<!--"),
    );
}

#[test]
fn go_config_matches_the_bundle() {
    let c = bracket_config("go");
    let tick = pair("go", "`");
    assert!(tick.not_in_string && !tick.not_in_comment, "{tick:?}");
    assert!(pair("go", "\"").not_in_string && !pair("go", "\"").not_in_comment);
    let quote = pair("go", "'");
    assert!(quote.not_in_string && quote.not_in_comment, "{quote:?}");
    assert_eq!(c.surround_close('`'), Some('`'));
    assert_eq!(c.surround_close('<'), None);
    assert_eq!(c.colorized, None);
}

#[test]
fn java_config_matches_the_bundle() {
    let c = bracket_config("java");
    let doc = pair("java", "/**");
    assert_eq!(doc.close, " */");
    assert!(doc.not_in_string && !doc.not_in_comment, "{doc:?}");
    assert!(pair("java", "'").not_in_string);
    assert_eq!(c.surround_close('<'), Some('>'));
    assert_eq!(c.brackets, &[("{", "}"), ("[", "]"), ("(", ")")]);
}

#[test]
fn go_and_java_fold_rows_match_the_bundle() {
    assert_fold_row(
        "go",
        false,
        Some((r"^\s*//\s*#?region\b", r"^\s*//\s*#?endregion\b")),
        Some("/*"),
    );
    assert_fold_row(
        "java",
        false,
        Some((
            r"^\s*//\s*(?:(?:#?region\b)|(?:<editor-fold\b))",
            r"^\s*//\s*(?:(?:#?endregion\b)|(?:</editor-fold>))",
        )),
        Some("/*"),
    );
}

#[test]
fn c_and_cpp_share_the_bundle_config() {
    assert!(std::ptr::eq(bracket_config("c"), bracket_config("cpp")));
    let c = bracket_config("c");
    let block = pair("c", "/*");
    assert_eq!(block.close, "*/");
    assert!(block.not_in_string && block.not_in_comment);
    let doc = pair("c", "/**");
    assert_eq!(doc.close, " */");
    assert!(doc.not_in_string && !doc.not_in_comment);
    let quote = pair("c", "'");
    assert!(quote.not_in_string && quote.not_in_comment);
    assert_eq!(c.auto_closing_pairs[0].open, "[", "the bundle's order");
    assert_eq!(c.surround_close('<'), Some('>'));
}

#[test]
fn c_and_cpp_fold_rows_match_the_bundle() {
    for id in ["c", "cpp"] {
        assert_fold_row(
            id,
            false,
            Some((
                r"^\s*#\s*pragma\s+region\b",
                r"^\s*#\s*pragma\s+endregion\b",
            )),
            Some("/*"),
        );
    }
}

#[test]
fn ruby_config_matches_the_bundle() {
    let c = bracket_config("ruby");
    for q in ["\"", "'", "`"] {
        let p = pair("ruby", q);
        assert!(p.not_in_string && !p.not_in_comment, "{p:?}");
    }
    assert_eq!(c.surround_close('`'), Some('`'));
    assert_eq!(c.brackets, &[("{", "}"), ("[", "]"), ("(", ")")]);
}

#[test]
fn ruby_fold_row_matches_the_bundle() {
    assert_fold_row("ruby", false, None, Some("=begin"));
}
