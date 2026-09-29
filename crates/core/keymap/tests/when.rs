use nv_keymap::{ContextKeys, Value, WhenExpr, WhenParseError};

fn ctx() -> ContextKeys {
    let mut c = ContextKeys::new();
    c.set_bool("editorTextFocus", true);
    c.set_bool("editorHasSelection", false);
    c.set("editorLangId", "rust");
    c.set("workbench.panel.count", 2.0);
    c
}

fn eval(s: &str) -> bool {
    WhenExpr::parse(s).unwrap().eval(&ctx())
}

#[test]
fn bare_key_and_negation() {
    assert!(eval("editorTextFocus"));
    assert!(!eval("!editorTextFocus"));
    assert!(!eval("editorHasSelection"));
    assert!(eval("!editorHasSelection"));
}

#[test]
fn unknown_key_is_false() {
    assert!(!eval("noSuchKey"));
    assert!(eval("!noSuchKey"));
}

#[test]
fn and_or_precedence_and_parens() {
    // && binds tighter than ||
    assert!(eval(
        "editorHasSelection || editorTextFocus && !editorHasSelection"
    ));
    assert!(!eval(
        "(editorHasSelection || editorTextFocus) && editorHasSelection"
    ));
    assert!(eval("!(editorHasSelection && editorTextFocus)"));
}

#[test]
fn equality_with_quoted_and_bare_values() {
    assert!(eval("editorLangId == rust"));
    assert!(eval("editorLangId == 'rust'"));
    assert!(eval("editorLangId != 'python'"));
    assert!(!eval("editorLangId == 'python'"));
    assert!(eval("editorTextFocus == true"));
}

#[test]
fn numeric_comparisons() {
    assert!(eval("workbench.panel.count > 1"));
    assert!(eval("workbench.panel.count < 3"));
    assert!(eval("workbench.panel.count >= 2"));
    assert!(eval("workbench.panel.count <= 2"));
    assert!(!eval("workbench.panel.count > 2"));
    // `>` and `<` terminate a bare word, so whitespace around them is optional here.
    assert!(eval("workbench.panel.count>1"));
    assert!(!eval("workbench.panel.count<1"));
}

#[test]
fn numeric_comparison_with_non_number_operands_is_safe() {
    // Non-numeric right-hand side is a parse error, not a panic or a silent false.
    assert!(matches!(
        WhenExpr::parse("workbench.panel.count >= abc"),
        Err(WhenParseError::Unexpected(..))
    ));
    assert!(matches!(
        WhenExpr::parse("workbench.panel.count <= 'x'"),
        Err(WhenParseError::Unexpected(..))
    ));
    assert_eq!(
        WhenExpr::parse("workbench.panel.count >=").unwrap_err(),
        WhenParseError::Eof
    );
    // Non-numeric or unset context value compares false.
    assert!(!eval("editorLangId >= 2"));
    assert!(!eval("editorLangId <= 2"));
    assert!(!eval("noSuchKey >= 0"));
    assert!(!eval("editorTextFocus <= 5"));
}

#[test]
fn regex_match() {
    assert!(eval("editorLangId =~ /^ru/"));
    assert!(eval("editorLangId =~ /RUST/i"));
    assert!(!eval("editorLangId =~ /^py/"));
}

#[test]
fn in_and_not_in_against_string_list_value() {
    let mut c = ctx();
    c.set("supportedLangs", Value::Str("rust,python".into()));
    let e = WhenExpr::parse("editorLangId in supportedLangs").unwrap();
    assert!(e.eval(&c));
    let e = WhenExpr::parse("editorLangId not in supportedLangs").unwrap();
    assert!(!e.eval(&c));
}

#[test]
fn parse_errors() {
    assert!(WhenExpr::parse("").is_err());
    assert!(WhenExpr::parse("a &&").is_err());
    assert!(WhenExpr::parse("(a").is_err());
    assert!(WhenExpr::parse("a == ").is_err());
}

#[test]
fn context_keys_set_get_remove() {
    let mut c = ContextKeys::new();
    assert!(!c.is_true("x"));
    c.set_bool("x", true);
    assert!(c.is_true("x"));
    assert_eq!(c.get("x"), Some(&Value::Bool(true)));
    c.remove("x");
    assert!(!c.is_true("x"));
}

#[test]
fn non_ascii_input_never_panics() {
    // 0xA0 is a UTF-8 continuation byte of `à` and also NBSP when misread as a char.
    for input in [
        "café",
        "cafà",
        "a == é",
        "é",
        "é == é",
        "a =~ /é/",
        "a == 'é'",
        "日本語 && !é",
    ] {
        let _ = WhenExpr::parse(input);
    }
    let mut c = ctx();
    c.set("editorLangId", "café");
    assert!(WhenExpr::parse("editorLangId == café").unwrap().eval(&c));
    assert!(WhenExpr::parse("editorLangId == 'café'").unwrap().eval(&c));
    assert!(!WhenExpr::parse("editorLangId == cafe").unwrap().eval(&c));
    assert!(WhenExpr::parse("é").is_ok());
}

#[test]
fn deep_nesting_is_rejected_not_overflowed() {
    let parens = format!("{}a{}", "(".repeat(1000), ")".repeat(1000));
    assert_eq!(
        WhenExpr::parse(&parens).unwrap_err(),
        WhenParseError::TooDeep
    );
    let bangs = format!("{}a", "!".repeat(1000));
    assert_eq!(
        WhenExpr::parse(&bangs).unwrap_err(),
        WhenParseError::TooDeep
    );
    // Unbalanced and very deep still errors cleanly.
    assert!(WhenExpr::parse(&"(".repeat(1000)).is_err());
    // Reasonable nesting still works.
    let ok = format!("{}editorTextFocus{}", "(".repeat(20), ")".repeat(20));
    assert!(eval(&ok));
    let ok = format!("{}editorHasSelection", "!".repeat(20));
    assert!(!eval(&ok));
}

#[test]
fn bad_regex_and_unterminated_literals_report_variants() {
    assert!(matches!(
        WhenExpr::parse("a =~ /(/"),
        Err(WhenParseError::BadRegex(_))
    ));
    assert_eq!(WhenExpr::parse("a == 'x").unwrap_err(), WhenParseError::Eof);
    assert_eq!(WhenExpr::parse("a =~ /x").unwrap_err(), WhenParseError::Eof);
    // A regex literal must follow `=~`.
    assert!(matches!(
        WhenExpr::parse("a =~ x"),
        Err(WhenParseError::Unexpected(..))
    ));
}

#[test]
fn regex_literal_honors_escaped_slash_and_character_classes() {
    let mut c = ctx();
    c.set("resourcePath", "/proj/src/main.rs");
    let e = WhenExpr::parse(r"resourcePath =~ /\/src\//").unwrap();
    assert!(e.eval(&c));
    let e = WhenExpr::parse(r"resourcePath =~ /\/lib\//").unwrap();
    assert!(!e.eval(&c));
    // `/` inside a character class does not end the literal.
    let e = WhenExpr::parse("resourcePath =~ /[/]src/").unwrap();
    assert!(e.eval(&c));
    // Flags after an escaped-slash literal still apply, and && continues to parse.
    let e = WhenExpr::parse(r"resourcePath =~ /\/SRC\//i && editorTextFocus").unwrap();
    assert!(e.eval(&c));
}

#[test]
fn boolean_equality_on_unset_keys_matches_vscode() {
    // VS Code rewrites `key == false` to `!key`, so an unset key satisfies it.
    assert!(eval("noSuchKey == false"));
    assert!(!eval("noSuchKey == true"));
    assert!(!eval("noSuchKey != false"));
    assert!(eval("noSuchKey != true"));
    // Set keys behave as before.
    assert!(eval("editorHasSelection == false"));
    assert!(!eval("editorHasSelection == true"));
    assert!(eval("editorTextFocus == true"));
    // Non-bool literals against an unset key stay false / true for `!=`.
    assert!(!eval("noSuchKey == rust"));
    assert!(eval("noSuchKey != rust"));
}
