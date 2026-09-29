use nv_keymap::{ContextKeys, Value, WhenExpr};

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
fn numeric_comparisons_require_whitespace() {
    assert!(eval("workbench.panel.count > 1"));
    assert!(eval("workbench.panel.count < 3"));
    assert!(eval("workbench.panel.count >= 2"));
    assert!(!eval("workbench.panel.count > 2"));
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
