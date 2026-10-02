use nv_keymap::{ContextKeys, Keymap, Layer, Resolution, parse_key_sequence};

fn chord(s: &str) -> nv_keymap::KeyChord {
    parse_key_sequence(s).unwrap().remove(0)
}

fn all(_: &str) -> bool {
    true
}

const DEFAULTS: &str = r#"[
  { "key": "shift+cmd+p", "command": "workbench.action.showCommands" },
  { "key": "cmd+b", "command": "workbench.action.toggleSidebarVisibility" },
  { "key": "escape", "command": "workbench.action.closeQuickOpen", "when": "inQuickOpen" },
  { "key": "escape", "command": "editor.action.cancel", "when": "editorTextFocus" },
  { "key": "cmd+k", "command": "some.chordPrefixNeverMatchesAlone" },
  { "key": "cmd+k cmd+s", "command": "workbench.action.openGlobalKeybindings" }
]"#;

#[test]
fn resolves_single_chord_highest_precedence_when_true() {
    let mut km = Keymap::new();
    let report = km.load_layer(Layer::Default, DEFAULTS, &all);
    assert_eq!(report.loaded, 6);
    let ctx = ContextKeys::new();
    match km.resolve(&[], &chord("shift+cmd+p"), &ctx) {
        Resolution::Match { command, .. } => assert_eq!(command, "workbench.action.showCommands"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn when_false_falls_through_to_lower_precedence() {
    let mut km = Keymap::new();
    km.load_layer(Layer::Default, DEFAULTS, &all);
    let mut ctx = ContextKeys::new();
    ctx.set_bool("editorTextFocus", true);
    // Both escape bindings exist; inQuickOpen is false so editor.action.cancel wins.
    match km.resolve(&[], &chord("escape"), &ctx) {
        Resolution::Match { command, .. } => assert_eq!(command, "editor.action.cancel"),
        other => panic!("{other:?}"),
    }
    ctx.set_bool("inQuickOpen", true);
    // Later-defined (higher precedence) among when-true wins: editor.action.cancel is later in file.
    match km.resolve(&[], &chord("escape"), &ctx) {
        Resolution::Match { command, .. } => assert_eq!(command, "editor.action.cancel"),
        other => panic!("{other:?}"),
    }
    ctx.set_bool("editorTextFocus", false);
    match km.resolve(&[], &chord("escape"), &ctx) {
        Resolution::Match { command, .. } => assert_eq!(command, "workbench.action.closeQuickOpen"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn chord_prefix_is_pending_then_matches() {
    let mut km = Keymap::new();
    km.load_layer(Layer::Default, DEFAULTS, &all);
    let ctx = ContextKeys::new();
    // "cmd+k" alone is bound (lower precedence) but the chord (higher precedence) wins → Pending.
    assert!(matches!(
        km.resolve(&[], &chord("cmd+k"), &ctx),
        Resolution::Pending
    ));
    match km.resolve(&[chord("cmd+k")], &chord("cmd+s"), &ctx) {
        Resolution::Match { command, .. } => {
            assert_eq!(command, "workbench.action.openGlobalKeybindings")
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn pending_with_unrelated_key_is_nomatch() {
    let mut km = Keymap::new();
    km.load_layer(Layer::Default, DEFAULTS, &all);
    let ctx = ContextKeys::new();
    assert!(matches!(
        km.resolve(&[chord("cmd+k")], &chord("x"), &ctx),
        Resolution::NoMatch
    ));
}

#[test]
fn user_layer_overrides_default_and_removal_unbinds() {
    let mut km = Keymap::new();
    km.load_layer(Layer::Default, DEFAULTS, &all);
    let user = r#"[
      { "key": "cmd+b", "command": "workbench.action.togglePanel" },
      { "key": "shift+cmd+p", "command": "-workbench.action.showCommands" }
    ]"#;
    let report = km.load_layer(Layer::User, user, &all);
    assert_eq!(report.loaded, 1);
    assert_eq!(report.removed, 1);
    let ctx = ContextKeys::new();
    match km.resolve(&[], &chord("cmd+b"), &ctx) {
        Resolution::Match { command, .. } => assert_eq!(command, "workbench.action.togglePanel"),
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        km.resolve(&[], &chord("shift+cmd+p"), &ctx),
        Resolution::NoMatch
    ));
}

#[test]
fn unregistered_commands_are_dropped_with_count() {
    let mut km = Keymap::new();
    let registered = |id: &str| id == "workbench.action.showCommands";
    let report = km.load_layer(Layer::Default, DEFAULTS, &registered);
    assert_eq!(report.loaded, 1);
    assert_eq!(report.dropped_unregistered, 5);
    assert_eq!(km.len(), 1);
}

#[test]
fn invalid_entries_are_dropped_not_fatal() {
    let mut km = Keymap::new();
    let json = r#"[
      { "key": "hyper+p", "command": "a.b" },
      { "key": "cmd+p", "command": "a.b", "when": "(unbalanced" },
      { "command": "a.b" },
      { "key": "cmd+p", "command": "a.b", "args": { "n": 2 } }
    ]"#;
    let report = km.load_layer(Layer::Default, json, &all);
    assert_eq!(report.dropped_invalid, 3);
    assert_eq!(report.loaded, 1);
    match km.resolve(&[], &chord("cmd+p"), &ContextKeys::new()) {
        Resolution::Match { args, .. } => assert_eq!(args.get::<u32>("n"), Some(2)),
        other => panic!("{other:?}"),
    }
}

#[test]
fn malformed_json_loads_nothing() {
    let mut km = Keymap::new();
    let report = km.load_layer(Layer::Default, "{ not json", &all);
    assert_eq!(report.loaded, 0);
    assert_eq!(report.dropped_invalid, 1);
}

#[test]
fn bindings_for_command_lists_display_strings() {
    let mut km = Keymap::new();
    km.load_layer(Layer::Default, DEFAULTS, &all);
    assert_eq!(
        km.bindings_for("workbench.action.openGlobalKeybindings"),
        vec!["cmd+k cmd+s"]
    );
    assert_eq!(
        km.bindings_for("workbench.action.showCommands"),
        vec!["shift+cmd+p"]
    );
}

#[test]
fn the_primary_binding_is_the_last_one_whose_when_holds() {
    // VS Code `KeybindingResolver.lookupPrimaryKeybinding`: from the highest precedence down,
    // the first whose `when` matches the context; else the highest precedence one.
    let mut km = Keymap::new();
    let json = r#"[
      { "key": "shift+cmd+w", "command": "close.window" },
      { "key": "cmd+w", "command": "close.window", "when": "!editorIsOpen" }
    ]"#;
    km.load_layer(Layer::Default, json, &all);
    let mut ctx = ContextKeys::new();
    assert_eq!(
        km.primary_binding_for("close.window", &ctx).as_deref(),
        Some("cmd+w")
    );
    ctx.set_bool("editorIsOpen", true);
    assert_eq!(
        km.primary_binding_for("close.window", &ctx).as_deref(),
        Some("shift+cmd+w")
    );
    let json = r#"[{ "key": "cmd+q", "command": "only.when", "when": "never" }]"#;
    km.load_layer(Layer::User, json, &all);
    assert_eq!(
        km.primary_binding_for("only.when", &ctx).as_deref(),
        Some("cmd+q")
    );
    assert_eq!(km.primary_binding_for("unbound", &ctx), None);
}

fn good_pair_with(bad: &str) -> String {
    format!(
        r#"[
      {{ "key": "cmd+1", "command": "a.one" }},
      {bad},
      {{ "key": "cmd+2", "command": "a.two" }}
    ]"#
    )
}

#[test]
fn non_object_entry_is_skipped_individually() {
    let mut km = Keymap::new();
    let report = km.load_layer(Layer::Default, &good_pair_with("null"), &all);
    assert_eq!(report.loaded, 2);
    assert_eq!(report.dropped_invalid, 1);
    assert_eq!(km.len(), 2);
}

#[test]
fn non_string_command_is_skipped_individually() {
    let mut km = Keymap::new();
    let report = km.load_layer(
        Layer::Default,
        &good_pair_with(r#"{ "key": "cmd+3", "command": 5 }"#),
        &all,
    );
    assert_eq!(report.loaded, 2);
    assert_eq!(report.dropped_invalid, 1);
}

#[test]
fn non_string_key_is_skipped_individually() {
    let mut km = Keymap::new();
    let report = km.load_layer(
        Layer::Default,
        &good_pair_with(r#"{ "key": 7, "command": "a.three" }"#),
        &all,
    );
    assert_eq!(report.loaded, 2);
    assert_eq!(report.dropped_invalid, 1);
}

#[test]
fn non_string_when_is_skipped_individually() {
    let mut km = Keymap::new();
    let report = km.load_layer(
        Layer::Default,
        &good_pair_with(r#"{ "key": "cmd+3", "command": "a.three", "when": true }"#),
        &all,
    );
    assert_eq!(report.loaded, 2);
    assert_eq!(report.dropped_invalid, 1);
}

#[test]
fn non_array_top_level_is_one_layer_failure() {
    let mut km = Keymap::new();
    let report = km.load_layer(
        Layer::Default,
        r#"{ "key": "cmd+1", "command": "a.one" }"#,
        &all,
    );
    assert_eq!(report.loaded, 0);
    assert_eq!(report.dropped_invalid, 1);
}

#[test]
fn resolve_chords_where_skips_rejected_commands() {
    let mut km = Keymap::new();
    km.load_layer(
        Layer::Default,
        r#"[
          { "key": "cmd+c", "command": "workbench.copy" },
          { "key": "cmd+c", "command": "editor.copy" },
          { "key": "cmd+k cmd+c", "command": "editor.comment" }
        ]"#,
        &all,
    );
    let ctx = ContextKeys::new();
    let not_editor = |c: &str| !c.starts_with("editor.");
    // The rejected, higher-precedence binding falls through to the lower one.
    match km
        .resolve_chords_where(&[], &[chord("cmd+c")], &ctx, &not_editor)
        .0
    {
        Resolution::Match { command, .. } => assert_eq!(command, "workbench.copy"),
        other => panic!("{other:?}"),
    }
    // A prefix that only rejected bindings continue is not pending.
    assert_eq!(
        km.resolve_chords_where(&[], &[chord("cmd+k")], &ctx, &not_editor),
        (Resolution::NoMatch, None)
    );
    assert_eq!(
        km.resolve_chords(&[], &[chord("cmd+k")], &ctx).0,
        Resolution::Pending
    );
}

const TERMINAL: &str = r#"[
  { "key": "ctrl+cmd+left", "command": "global.moveEditor" },
  { "key": "ctrl+cmd+left", "command": "terminal.notImplemented",
    "when": "terminalFocus && terminalProcessSupported" },
  { "key": "shift+cmd+f", "command": "global.findInFiles" },
  { "key": "shift+cmd+f", "command": "terminal.alsoNotImplemented",
    "when": "terminalFocus && terminalTextSelected" },
  { "key": "cmd+j", "command": "other.notImplemented", "when": "editorTextFocus" },
  { "key": "cmd+j", "command": "mixed.notImplemented",
    "when": "terminalFocus || editorTextFocus" },
  { "key": "shift+cmd+c", "command": "negated.notImplemented",
    "when": "!isSessionsWindow && !terminalFocus" },
  { "key": "shift+cmd+c", "command": "equals.notImplemented",
    "when": "terminalFocus == false" }
]"#;

fn implemented(id: &str) -> bool {
    id.starts_with("global.")
}

/// A default binding of the terminal whose command is not implemented still takes its key
/// while the terminal has the focus, as in VS Code, where it outranks the global binding
/// registered before it: dropping it would let that global command run.
#[test]
fn an_unimplemented_terminal_binding_still_shadows_the_global_one() {
    let mut km = Keymap::new();
    let report = km.load_layer(Layer::Default, TERMINAL, &implemented);
    assert_eq!((report.loaded, report.dropped_unregistered), (2, 6));
    let resolve = |ctx: &ContextKeys, key: &str| match km.resolve(&[], &chord(key), ctx) {
        Resolution::Match { command, .. } => command,
        other => format!("{other:?}"),
    };
    let mut ctx = ContextKeys::new();
    assert_eq!(resolve(&ctx, "ctrl+cmd+left"), "global.moveEditor");
    ctx.set_bool("terminalFocus", true);
    ctx.set_bool("terminalProcessSupported", true);
    assert_eq!(resolve(&ctx, "ctrl+cmd+left"), "terminal.notImplemented");
    // Not when the terminal's condition does not hold.
    assert_eq!(resolve(&ctx, "shift+cmd+f"), "global.findInFiles");
    ctx.set_bool("terminalTextSelected", true);
    assert_eq!(resolve(&ctx, "shift+cmd+f"), "terminal.alsoNotImplemented");
    // A binding that does not need the terminal in every branch is dropped, as always.
    let mut ctx = ContextKeys::new();
    ctx.set_bool("editorTextFocus", true);
    assert!(resolve(&ctx, "cmd+j").contains("NoMatch"));
    // Nor one that holds where the terminal does not have the focus: it would claim its key
    // everywhere else, to no command.
    assert!(resolve(&ctx, "shift+cmd+c").contains("NoMatch"));
    // And so is any in the user's layer (the user's own keybindings.json).
    let mut user = Keymap::new();
    let report = user.load_layer(Layer::User, TERMINAL, &implemented);
    assert_eq!((report.loaded, report.dropped_unregistered), (2, 6));
    assert!(matches!(
        user.resolve(&[], &chord("ctrl+cmd+left"), &{
            let mut c = ContextKeys::new();
            c.set_bool("terminalFocus", true);
            c.set_bool("terminalProcessSupported", true);
            c
        }),
        Resolution::Match { command, .. } if command == "global.moveEditor"
    ));
}
