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
