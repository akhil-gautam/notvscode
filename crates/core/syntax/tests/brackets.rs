use nv_syntax::{LanguageRegistry, SyntaxState};
use nv_text::Rope;
use std::ops::Range;

fn regions(
    src: &str,
    lang: &str,
    range: Range<usize>,
    angles: &[&str],
) -> (Vec<String>, Vec<usize>) {
    let reg = LanguageRegistry::builtin();
    let rope = Rope::from_str(src);
    let mut s = SyntaxState::new(reg.by_id(lang).unwrap(), &rope);
    let r = s.bracket_regions(range, angles).expect("a tree");
    (
        r.skip.iter().map(|k| src[k.clone()].to_string()).collect(),
        r.angles,
    )
}

#[test]
fn rust_strings_comments_and_chars_are_skipped() {
    let src = "fn f() { let s = \"(\"; // )\n let c = '['; /* { */ }\n";
    let (skip, _) = regions(src, "rust", 0..src.len(), &[]);
    assert_eq!(skip, ["\"(\"", "// )", "'['", "/* { */"]);
}

#[test]
fn a_template_substitution_is_code_inside_a_string() {
    let src = "const s = `a(${f(x)})b`;";
    let (skip, _) = regions(src, "typescript", 0..src.len(), &[]);
    // The text around `${…}` is string; the substitution itself is code.
    assert_eq!(skip, ["`a(", ")b`"]);
}

#[test]
fn nested_strings_inside_a_substitution_are_skipped_too() {
    let src = "const s = `x${ \"}\" }y`;";
    let (skip, _) = regions(src, "typescript", 0..src.len(), &[]);
    assert_eq!(skip, ["`x", "\"}\"", "y`"]);
}

#[test]
fn only_the_window_is_walked() {
    let src = "// one (\nlet a = \"two (\";\n// three (\n";
    let start = src.find("let").unwrap();
    let (skip, _) = regions(src, "rust", start..start + 15, &[]);
    assert_eq!(skip, ["\"two (\""]);
}

#[test]
fn angle_brackets_count_only_in_type_arguments() {
    let src = "const a = b < c; type T = Array<number>; const f = (x: number) => <T>x > 1;";
    let (_, angles) = regions(
        src,
        "typescript",
        0..src.len(),
        &["type_arguments", "type_parameters"],
    );
    let at = |s: &str| src.find(s).unwrap();
    assert_eq!(angles, [at("<number"), at("number>") + 6]);
}

#[test]
fn nested_type_arguments_come_back_sorted() {
    let src = "type X = Array<Map<K, V>>;";
    let (_, angles) = regions(
        src,
        "typescript",
        0..src.len(),
        &["type_arguments", "type_parameters"],
    );
    let at = |s: &str| src.find(s).unwrap();
    assert_eq!(angles, [at("<Map"), at("<K"), at(">>"), at(">>") + 1]);
}

#[test]
fn regexes_python_strings_and_json_strings_are_skipped() {
    let src = "const r = /\\(/;";
    let (skip, _) = regions(src, "javascript", 0..src.len(), &[]);
    assert_eq!(skip, ["/\\(/"]);
    let src = "x = f\"{a(}\"  # )\n";
    let (skip, _) = regions(src, "python", 0..src.len(), &[]);
    assert_eq!(skip, ["f\"{a(}\"", "# )"]);
    let src = "{\"k(\": 1}";
    let (skip, _) = regions(src, "json", 0..src.len(), &[]);
    assert_eq!(skip, ["\"k(\""]);
}

fn state(src: &str, lang: &str) -> SyntaxState {
    let reg = LanguageRegistry::builtin();
    SyntaxState::new(reg.by_id(lang).unwrap(), &Rope::from_str(src))
}

const PAIRS: &[(&str, &str)] = &[("${", "}"), ("{", "}"), ("[", "]"), ("(", ")")];

#[test]
fn only_a_template_substitution_opens_with_dollar_brace() {
    let src = "const a = `x${y}`; const b = <span>${price}</span>;";
    let mut s = state(src, "typescriptreact");
    let r = s.bracket_regions(0..src.len(), &[]).expect("a tree");
    // The `${` of the template; the one in the JSX text is `$` and a `{`.
    assert_eq!(r.template_opens, [src.find("${y").unwrap()]);
}

#[test]
fn the_template_opens_of_a_window_are_those_in_it() {
    let src = "a(`${x}`);\nb(`${y}`);\n";
    let mut s = state(src, "typescript");
    let second = src.find('\n').unwrap() + 1;
    let r = s.bracket_regions(second..src.len(), &[]).expect("a tree");
    assert_eq!(r.template_opens, [src.rfind("${").unwrap()]);
}

#[test]
fn the_pairs_open_around_an_offset_come_from_its_ancestors() {
    let src = "{\"a\": [1, {\"b\": (2)}, 3], \"c\": 4}";
    let mut s = state(src, "json");
    let at = src.find("2").unwrap();
    // `{`, `[`, `{` open around the `2`: pair indices into PAIRS, outermost first.
    let json: &[(&str, &str)] = &[("{", "}"), ("[", "]")];
    assert_eq!(s.open_brackets_at(at, json, &[]), Some(vec![0, 1, 0]));
    // Past the inner object: `{` and `[`.
    let at = src.find(" 3").unwrap();
    assert_eq!(s.open_brackets_at(at, json, &[]), Some(vec![0, 1]));
    // Past everything: none. At the start: none.
    assert_eq!(s.open_brackets_at(src.len(), json, &[]), Some(vec![]));
    assert_eq!(s.open_brackets_at(0, json, &[]), Some(vec![]));
}

#[test]
fn open_pairs_in_rust_code_and_a_template_substitution() {
    let src = "fn f() {\n    g(a, [1,\n    2]);\n}\n";
    let mut s = state(src, "rust");
    let at = src.find("2]").unwrap();
    let rust: &[(&str, &str)] = &[("{", "}"), ("[", "]"), ("(", ")")];
    assert_eq!(s.open_brackets_at(at, rust, &[]), Some(vec![0, 2, 1]));
    let src = "const s = `a${f(\n x)}`;";
    let mut s = state(src, "typescript");
    let at = src.find(" x").unwrap();
    assert_eq!(s.open_brackets_at(at, PAIRS, &[]), Some(vec![0, 3]));
}

#[test]
fn a_type_argument_list_is_an_open_pair_only_for_the_angle_parents() {
    let src = "let x: Array<\n  number> = f(a < b);";
    let mut s = state(src, "typescript");
    let at = src.find("  number").unwrap();
    let ts: &[(&str, &str)] = &[("(", ")"), ("<", ">")];
    assert_eq!(
        s.open_brackets_at(at, ts, &["type_arguments"]),
        Some(vec![1])
    );
    assert_eq!(s.open_brackets_at(at, ts, &[]), Some(vec![]));
}

#[test]
fn a_closer_is_found_from_its_opener_through_the_tree() {
    let src = "{\"a\": [1, 2], \"b\": [3";
    let mut s = state(src, "json");
    let json: &[(&str, &str)] = &[("{", "}"), ("[", "]")];
    assert_eq!(s.has_closer(src.find("[1").unwrap(), json), Some(true));
    // Unclosed in the text: the tree has a missing or no closer.
    assert_eq!(s.has_closer(src.find("[3").unwrap(), json), Some(false));
    assert_eq!(s.has_closer(0, json), Some(false));
}

#[test]
fn a_closer_is_found_in_constant_time_for_a_huge_array() {
    let src = format!("[{}0]", "1,".repeat(300_000));
    let mut s = state(&src, "json");
    assert!(s.wait_idle(std::time::Duration::from_secs(60)));
    let json: &[(&str, &str)] = &[("{", "}"), ("[", "]")];
    let t = std::time::Instant::now();
    assert_eq!(s.has_closer(0, json), Some(true));
    assert!(t.elapsed().as_millis() < 50, "{:?}", t.elapsed());
}

#[test]
fn yaml_quoted_scalars_plain_scalars_and_comments_are_skipped() {
    // Plain keys are strings too: VS Code scopes them `string.unquoted.plain.yaml
    // entity.name.tag.yaml`, a String token, so brackets in keys do not pair either.
    let src = "k: \"(\" # )\nj: 'x{'\nm: a(b\n";
    let (skip, _) = regions(src, "yaml", 0..src.len(), &[]);
    assert_eq!(skip, ["k", "\"(\"", "# )", "j", "'x{'", "m", "a(b"]);
}

#[test]
fn shell_strings_comments_and_heredocs_are_skipped() {
    let src = "echo \"(\" # )\ncat <<EOF\n{\nEOF\n";
    let (skip, _) = regions(src, "shellscript", 0..src.len(), &[]);
    assert!(skip.contains(&"\"(\"".to_string()), "{skip:?}");
    assert!(skip.contains(&"# )".to_string()), "{skip:?}");
    assert!(skip.iter().any(|s| s.contains('{')), "{skip:?}");
}

#[test]
fn xml_start_tag_angles_are_brackets() {
    let src = "<a b=\"x\">t</a>";
    let (skip, angles) = regions(src, "xml", 0..src.len(), &["STag"]);
    assert_eq!(skip, ["\"x\""]);
    assert_eq!(angles, [0, 8]);
}

#[test]
fn go_runes_strings_raw_strings_and_comments_are_skipped() {
    let src = "x := '(' + \"[\" + `{`  // )\n";
    let (skip, _) = regions(src, "go", 0..src.len(), &[]);
    assert_eq!(skip, ["'('", "\"[\"", "`{`", "// )"]);
}

#[test]
fn java_chars_strings_and_comments_are_skipped() {
    let src = "char c = '('; String s = \"[\"; // )\n";
    let (skip, _) = regions(src, "java", 0..src.len(), &[]);
    assert_eq!(skip, ["'('", "\"[\"", "// )"]);
}

#[test]
fn c_chars_strings_includes_and_comments_are_skipped() {
    let src = "char c = '('; const char *s = \"[\"; /* ) */ // }\n#include <a(b>\n";
    let (skip, _) = regions(src, "c", 0..src.len(), &[]);
    assert_eq!(skip, ["'('", "\"[\"", "/* ) */", "// }", "<a(b>"]);
}

#[test]
fn ruby_strings_symbols_regexes_and_comments_are_skipped() {
    let src = "x = \"(\" + '[' # )\ny = /{/\n";
    let (skip, _) = regions(src, "ruby", 0..src.len(), &[]);
    assert_eq!(skip, ["\"(\"", "'['", "# )", "/{/"]);
}
