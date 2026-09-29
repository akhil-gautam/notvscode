use nv_keymap::{ContextKeys, Keymap, Resolution, WhenExpr, parse_key_sequence};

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
fn a_removal_with_when_removes_only_the_equivalent_binding() {
    let mut km = Keymap::new();
    km.load_layer(DEFAULTS, &all);
    // Same clause with its operands swapped and different spacing: still equivalent.
    let user = r#"[
      { "key": "escape", "command": "-cancelSelection", "when": "textInputFocus&&editorHasSelection" },
      { "key": "escape", "command": "-removeSecondaryCursors", "when": "editorHasMultipleSelections" }
    ]"#;
    let report = km.load_layer(user, &all);
    assert_eq!(report.removed, 1);
    let mut ctx = ContextKeys::new();
    ctx.set_bool("textInputFocus", true);
    ctx.set_bool("editorHasSelection", true);
    assert_eq!(
        matched(&km, "escape", &ctx),
        None,
        "cancelSelection is gone"
    );
    ctx.set_bool("editorHasSelection", false);
    ctx.set_bool("editorHasMultipleSelections", true);
    assert_eq!(
        matched(&km, "escape", &ctx).as_deref(),
        Some("removeSecondaryCursors"),
        "a non-equivalent when removes nothing"
    );
}

#[test]
fn a_removal_without_key_removes_every_binding_of_the_command() {
    let mut km = Keymap::new();
    km.load_layer(DEFAULTS, &all);
    km.load_layer(
        r#"[{ "key": "cmd+d", "command": "editor.action.addSelectionToNextFindMatch" }]"#,
        &all,
    );
    let report = km.load_layer(
        r#"[{ "command": "-editor.action.addSelectionToNextFindMatch" }]"#,
        &all,
    );
    assert_eq!(report.removed, 2);
    assert!(
        km.bindings_for("editor.action.addSelectionToNextFindMatch")
            .is_empty()
    );
    assert_eq!(
        km.bindings_for("editor.action.moveSelectionToNextFindMatch"),
        vec!["cmd+k cmd+d"]
    );
}

#[test]
fn a_removal_with_a_bad_when_is_invalid_and_removes_nothing() {
    let mut km = Keymap::new();
    km.load_layer(DEFAULTS, &all);
    let report = km.load_layer(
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
