//! Transform case (VS Code 1.143.0 `linesOperations`: base `qZ` WB 3105823, upper `x7i`
//! 3106384, lower `_7i` 3106560, title `sXt` 3107044, snake `ZSt` 3107419, camel `eyt`
//! 3107879, pascal `aXt` 3108526, kebab `cXt` 3109179).
use nv_editor::testing::{editor, exec, run};
use nv_editor::transform_case::{
    to_camel_case, to_kebab_case, to_lower, to_pascal_case, to_snake_case, to_title_case, to_upper,
};

const UP: &str = "editor.action.transformToUppercase";
const LOWER: &str = "editor.action.transformToLowercase";
const TITLE: &str = "editor.action.transformToTitlecase";
const SNAKE: &str = "editor.action.transformToSnakecase";
const CAMEL: &str = "editor.action.transformToCamelcase";
const PASCAL: &str = "editor.action.transformToPascalcase";
const KEBAB: &str = "editor.action.transformToKebabcase";

#[test]
fn pure_transforms_match_the_regexes() {
    assert_eq!(to_title_case("hello wORLD it's"), "Hello World It's");
    assert_eq!(to_title_case("ÉCOLE élève"), "École Élève");
    assert_eq!(to_title_case("foo-bar_baz"), "Foo-Bar_Baz");
    assert_eq!(to_title_case("3d model"), "3d Model");
    assert_eq!(to_title_case("o'neil's"), "O'neil's");
    assert_eq!(to_title_case("'tis"), "'Tis");
    assert_eq!(to_title_case(""), "");
    // A line break is a boundary.
    assert_eq!(to_title_case("a\nb"), "A\nB");

    assert_eq!(to_snake_case("helloWorld"), "hello_world");
    assert_eq!(to_snake_case("parseHTTPRequest"), "parse_http_request");
    assert_eq!(to_snake_case("Foo Bar"), "foo bar");
    assert_eq!(to_snake_case("already_snake"), "already_snake");
    assert_eq!(to_snake_case("a1B"), "a1b");

    assert_eq!(to_camel_case("hello_world-foo bar"), "helloWorldFooBar");
    assert_eq!(to_camel_case("Hello_world"), "helloWorld");
    assert_eq!(to_camel_case("HTTP_server"), "HTTPServer");
    assert_eq!(to_camel_case("a_b\nc d"), "aB\nc d");
    assert_eq!(to_camel_case("__a"), "A");
    // `substring(0, 1)` is half of a surrogate pair, which has no upper case.
    assert_eq!(to_camel_case("a_\u{10428}b"), "a\u{10428}b");
    // Pre-audit T11-05: `validWordStart` is `gmu`, so every line of the first part.
    assert_eq!(to_camel_case("Ab\nCd_ef"), "ab\ncdEf");

    assert_eq!(to_pascal_case("hello_world"), "HelloWorld");
    assert_eq!(to_pascal_case("foo.bar_baz"), "Foo.BarBaz");
    assert_eq!(to_pascal_case("HTTP_server"), "HttpServer");
    assert_eq!(to_pascal_case("a b"), "AB");
    assert_eq!(to_pascal_case("x"), "X");
    // Pre-audit T11-06: `upperCaseWordMatcher` is `mu`: any all-capitals line of a part.
    assert_eq!(to_pascal_case("x\nAB"), "X\nab");

    assert_eq!(to_kebab_case("helloWorld"), "hello-world");
    assert_eq!(to_kebab_case("snake_case_name"), "snake-case-name");
    assert_eq!(to_kebab_case("a_b_c"), "a-b_c");
    assert_eq!(to_kebab_case("parseHTTPRequest"), "parse-http-request");
    assert_eq!(to_kebab_case("Foo_Bar"), "foo-bar");

    assert_eq!(to_upper("straße"), "STRASSE");
    assert_eq!(to_lower("ÀB"), "àb");
}

#[test]
fn commands_transform_selections_and_words() {
    assert_eq!(run("«hello world|»", UP), "«HELLO WORLD|»");
    assert_eq!(run("hel|lo world", UP), "HEL|LO world");
    assert_eq!(run("«Hello|»", LOWER), "«hello|»");
    assert_eq!(run("a |  b", UP), "a |  b");
    assert_eq!(run("foo|  bar|", UP), "FOO|  BAR|");
    assert_eq!(run("«foo_bar|»", CAMEL), "«fooBar|»");
    // Pre-audit T11-07: six chars in is the end of `FooBar`.
    assert_eq!(run("foo_ba|r", PASCAL), "FooBar|");
    assert_eq!(run("«hello world|»", TITLE), "«Hello World|»");
    assert_eq!(run("«fooBar|»", SNAKE), "«foo_bar|»");
    assert_eq!(run("«fooBar|»", KEBAB), "«foo-bar|»");
    // The direction is kept.
    assert_eq!(run("«|foo_bar»", CAMEL), "«|fooBar»");
}

#[test]
fn case_transforms_change_length_without_losing_the_selection() {
    assert_eq!(run("«ß|» x", UP), "«SS|» x");
    assert_eq!(run("«|ß» x", UP), "«|SS» x");
    assert_eq!(run("stra|ße", UP), "STRA|SSE");
    // A cursor whose marker grew (`readSelectionFromMarkers`) collapses to the end.
    assert_eq!(run("ß|", UP), "SS|");
    // The cursor markers count UTF-16 units: one unit into `ﬁx` (3 bytes) stays one unit
    // into `FIX`.
    assert_eq!(run("ﬁ|x", UP), "F|IX");
    let mut ed = editor("«straße|» x");
    exec(&mut ed, UP);
    assert_eq!(exec(&mut ed, "undo"), "«straße|» x");
}

#[test]
fn overlapping_transforms_change_nothing() {
    // Pre-audit T11-09: `executeEdits` throws on overlapping ranges.
    assert_eq!(run("fo|o|", UP), "fo|o|");
    assert_eq!(run("«fo|»o|", UP), "«fo|»o|");
}
