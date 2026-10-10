use nv_keymap::{ContextKeys, Keymap, Layer, Resolution, WhenExpr, parse_key_sequence};

fn chord(s: &str) -> nv_keymap::KeyChord {
    parse_key_sequence(s).unwrap().remove(0)
}

fn all(_: &str) -> bool {
    true
}

fn matched(km: &Keymap, key: &str, ctx: &ContextKeys) -> Option<String> {
    match km.resolve(&[], &chord(key), ctx) {
        Resolution::Match { command, .. } => Some(command),
        _ => None,
    }
}

const DEFAULTS: &str = r#"[
  { "key": "escape", "command": "workbench.action.closeQuickOpen", "when": "inQuickOpen" },
  { "key": "escape", "command": "cancelSelection", "when": "editorHasSelection && textInputFocus" },
  { "key": "escape", "command": "removeSecondaryCursors", "when": "editorHasMultipleSelections && textInputFocus" },
  { "key": "cmd+d", "command": "editor.action.addSelectionToNextFindMatch", "when": "editorFocus" },
  { "key": "cmd+k cmd+d", "command": "editor.action.moveSelectionToNextFindMatch", "when": "editorFocus" }
]"#;

#[test]
fn a_removal_with_when_removes_bindings_whose_when_implies_it() {
    let mut km = Keymap::new();
    km.load_layer(Layer::Default, DEFAULTS, &all);
    // VS Code `whenIsEntirelyIncluded`: the default's when implies the removal's. The same
    // clause with its operands swapped and different spacing is included, and so is one
    // term of the default's `&&`.
    let user = r#"[
      { "key": "escape", "command": "-cancelSelection", "when": "textInputFocus&&editorHasSelection" },
      { "key": "escape", "command": "-removeSecondaryCursors", "when": "editorHasMultipleSelections" }
    ]"#;
    let report = km.load_layer(Layer::User, user, &all);
    assert_eq!(report.removed, 2);
    let mut ctx = ContextKeys::new();
    ctx.set_bool("textInputFocus", true);
    ctx.set_bool("editorHasSelection", true);
    ctx.set_bool("editorHasMultipleSelections", true);
    assert_eq!(matched(&km, "escape", &ctx), None);
}

#[test]
fn a_removal_when_matches_if_the_default_when_entirely_includes_it() {
    let removed = |default_when: &str, removal_when: &str| {
        let mut km = Keymap::new();
        let defaults =
            format!(r#"[{{ "key": "cmd+1", "command": "a.one", "when": "{default_when}" }}]"#);
        km.load_layer(Layer::Default, &defaults, &all);
        let user =
            format!(r#"[{{ "key": "cmd+1", "command": "-a.one", "when": "{removal_when}" }}]"#);
        km.load_layer(Layer::User, &user, &all).removed
    };
    assert_eq!(removed("a && b", "a"), 1);
    assert_eq!(removed("a && b", "a && c"), 0);
    assert_eq!(removed("a && b && c", "c && a"), 1);
    assert_eq!(removed("a", "a && b"), 0);
    // An `||` removal is implied by any of its terms; an `||` default only by a superset.
    assert_eq!(removed("a && b", "b || x"), 1);
    assert_eq!(removed("a || b", "a || b || c"), 1);
    assert_eq!(removed("a || b", "a"), 0);
    assert_eq!(removed("!a && b", "!a"), 1);
    assert_eq!(removed("a == 'x' && b", "a == 'y'"), 0);
}

#[test]
fn a_removal_without_key_removes_every_default_binding_of_the_command() {
    let mut km = Keymap::new();
    km.load_layer(Layer::Default, DEFAULTS, &all);
    km.load_layer(
        Layer::User,
        r#"[{ "key": "cmd+d", "command": "editor.action.addSelectionToNextFindMatch" }]"#,
        &all,
    );
    let report = km.load_layer(
        Layer::User,
        r#"[{ "command": "-editor.action.addSelectionToNextFindMatch" }]"#,
        &all,
    );
    // VS Code handleRemovals: a removal never touches a user binding.
    assert_eq!(report.removed, 1);
    assert_eq!(
        km.bindings_for("editor.action.addSelectionToNextFindMatch"),
        vec!["cmd+d"],
        "the user's own binding survives"
    );
    assert_eq!(
        km.bindings_for("editor.action.moveSelectionToNextFindMatch"),
        vec!["cmd+k cmd+d"]
    );
}

#[test]
fn a_removal_is_order_independent_within_a_layer() {
    for user in [
        r#"[{ "command": "-editor.action.addSelectionToNextFindMatch" },
            { "key": "cmd+e", "command": "editor.action.addSelectionToNextFindMatch" }]"#,
        r#"[{ "key": "cmd+e", "command": "editor.action.addSelectionToNextFindMatch" },
            { "command": "-editor.action.addSelectionToNextFindMatch" }]"#,
    ] {
        let mut km = Keymap::new();
        km.load_layer(Layer::Default, DEFAULTS, &all);
        let report = km.load_layer(Layer::User, user, &all);
        assert_eq!((report.loaded, report.removed), (1, 1), "{user}");
        assert_eq!(
            km.bindings_for("editor.action.addSelectionToNextFindMatch"),
            vec!["cmd+e"],
            "{user}"
        );
    }
    // A removal in a default layer also removes a default binding that follows it.
    let mut km = Keymap::new();
    let report = km.load_layer(
        Layer::Default,
        r#"[{ "command": "-a.one" }, { "key": "cmd+1", "command": "a.one" }]"#,
        &all,
    );
    assert_eq!((report.loaded, report.removed), (1, 1));
    assert!(km.bindings_for("a.one").is_empty());
}

#[test]
fn a_removal_whose_key_does_not_match_removes_nothing() {
    let mut km = Keymap::new();
    km.load_layer(Layer::Default, DEFAULTS, &all);
    let report = km.load_layer(
        Layer::User,
        r#"[{ "key": "cmd+e", "command": "-editor.action.addSelectionToNextFindMatch" },
            { "key": "cmd+d cmd+x", "command": "-editor.action.addSelectionToNextFindMatch" }]"#,
        &all,
    );
    assert_eq!(report.removed, 0);
    assert_eq!(
        km.bindings_for("editor.action.addSelectionToNextFindMatch"),
        vec!["cmd+d"]
    );
}

#[test]
fn a_removal_key_matches_as_a_chord_prefix() {
    let mut km = Keymap::new();
    km.load_layer(Layer::Default, DEFAULTS, &all);
    let report = km.load_layer(
        Layer::User,
        r#"[{ "key": "cmd+k", "command": "-editor.action.moveSelectionToNextFindMatch" }]"#,
        &all,
    );
    assert_eq!(report.removed, 1, "-cmd+k removes the cmd+k cmd+d default");
    assert!(
        km.bindings_for("editor.action.moveSelectionToNextFindMatch")
            .is_empty()
    );
}

#[test]
fn a_removal_with_when_leaves_a_binding_without_when() {
    let mut km = Keymap::new();
    km.load_layer(
        Layer::Default,
        r#"[{ "key": "cmd+1", "command": "a.one" }]"#,
        &all,
    );
    let report = km.load_layer(
        Layer::User,
        r#"[{ "key": "cmd+1", "command": "-a.one", "when": "editorFocus" }]"#,
        &all,
    );
    assert_eq!(report.removed, 0);
    assert_eq!(km.bindings_for("a.one"), vec!["cmd+1"]);
}

#[test]
fn a_removal_with_key_and_no_when_removes_every_when_of_that_key() {
    let mut km = Keymap::new();
    km.load_layer(
        Layer::Default,
        r#"[{ "key": "cmd+1", "command": "a.one", "when": "x" },
            { "key": "cmd+1", "command": "a.one", "when": "y && z" },
            { "key": "cmd+1", "command": "a.one" },
            { "key": "cmd+2", "command": "a.one" }]"#,
        &all,
    );
    let report = km.load_layer(
        Layer::User,
        r#"[{ "key": "cmd+1", "command": "-a.one" }]"#,
        &all,
    );
    assert_eq!(report.removed, 3);
    assert_eq!(km.bindings_for("a.one"), vec!["cmd+2"]);
}

#[test]
fn canonical_when_flattens_dedups_and_simplifies() {
    let c = |s: &str| WhenExpr::parse(s).unwrap().canonical();
    assert_eq!(c("(a && b) && c"), c("a && b && c"));
    assert_eq!(c("a || (b || c)"), c("c || b || a"));
    assert_eq!(c("(a && b) && (b && c)"), c("a && b && c"));
    assert_eq!(c("a && a"), c("a"));
    assert_eq!(c("a == true"), c("a"));
    assert_eq!(c("a != false"), c("a"));
    assert_eq!(c("a == false"), c("!a"));
    assert_eq!(c("a != true"), c("!a"));
    assert_eq!(c("x && a == true"), c("a && x"));
    assert_ne!(c("(a || b) && c"), c("a || b && c"));
    assert_ne!(c("k =~ /x/i"), c("k =~ /x/"));
    assert_eq!(c("k =~ /x/i"), c("k =~ /x/i"));
}

#[test]
fn a_removal_with_a_bad_when_is_invalid_and_removes_nothing() {
    let mut km = Keymap::new();
    km.load_layer(Layer::Default, DEFAULTS, &all);
    let report = km.load_layer(
        Layer::User,
        r#"[{ "key": "escape", "command": "-cancelSelection", "when": "(broken" }]"#,
        &all,
    );
    assert_eq!((report.removed, report.dropped_invalid), (0, 1));
}

#[test]
fn canonical_when_ignores_operand_order_and_spacing() {
    let a = WhenExpr::parse("editorFocus && !editorReadonly || inQuickOpen").unwrap();
    let b = WhenExpr::parse("inQuickOpen || !editorReadonly&&editorFocus").unwrap();
    assert_eq!(a.canonical(), b.canonical());
    let c = WhenExpr::parse("editorFocus || !editorReadonly && inQuickOpen").unwrap();
    assert_ne!(a.canonical(), c.canonical());
    assert_eq!(
        WhenExpr::parse("resourceExtname =~ /\\.rs$/ && config.x == 'on'")
            .unwrap()
            .keys(),
        vec!["resourceExtname", "config.x"]
    );
    assert_eq!(
        WhenExpr::parse("a in b && !a").unwrap().keys(),
        vec!["a", "b"]
    );
}

#[test]
fn later_layers_shadow_earlier_ones() {
    let mut app = ContextKeys::new();
    app.set_bool("isMac", true);
    app.set_bool("inQuickOpen", true);
    let mut window_a = ContextKeys::new();
    window_a.set_bool("inQuickOpen", false);
    let mut view = ContextKeys::new();
    view.set_bool("editorTextFocus", true);
    let ctx = ContextKeys::layered(&[&app, &window_a, &view]);
    assert!(ctx.is_true("isMac"));
    assert!(!ctx.is_true("inQuickOpen"), "the window layer wins");
    assert!(ctx.is_true("editorTextFocus"));
    // Layers stay independent: another window sees the app value.
    let window_b = ContextKeys::new();
    assert!(ContextKeys::layered(&[&app, &window_b]).is_true("inQuickOpen"));
    assert_eq!(ctx.iter().count(), 3);
}

#[test]
fn clearing_the_user_layer_brings_back_the_defaults_it_removed() {
    let mut km = Keymap::new();
    km.load_layer(
        Layer::Default,
        r#"[ { "key": "cmd+b", "command": "a.b" } ]"#,
        &|_| true,
    );
    let user = r#"[ { "key": "cmd+b", "command": "-a.b" }, { "key": "cmd+j", "command": "c.d" } ]"#;
    let report = km.load_layer(Layer::User, user, &|_| true);
    assert_eq!((report.removed, km.len()), (1, 1));
    km.clear_user_layer();
    assert_eq!(km.len(), 1);
    assert_eq!(km.bindings_for("a.b"), ["cmd+b"]);
    assert!(km.bindings_for("c.d").is_empty());
    // Loading again does not stack on the first load.
    km.load_layer(Layer::User, user, &|_| true);
    km.clear_user_layer();
    km.load_layer(Layer::User, user, &|_| true);
    assert_eq!(km.len(), 1);
    assert_eq!(km.bindings_for("c.d"), ["cmd+j"]);
    assert!(km.bindings_for("a.b").is_empty());
}
