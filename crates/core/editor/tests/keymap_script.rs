//! Drive the editor with key names through the real default macOS keymap, the way the shell
//! will: resolve each chord with editor context keys, run the matched editor command, and
//! treat an unmatched printable key as typed text.
use nv_command::Args;
use nv_editor::{
    Editor, EditorOptions, find_command,
    testing::{editor_with, marked},
};
use nv_keymap::{ContextKeys, KeyboardLayout, Keymap, Resolution, parse_key_sequence};

/// The whole default keymap, not just its editor commands, so a chord bound to a workbench
/// command resolves to it (and is reported) instead of falling through to the editor.
fn keymap() -> Keymap {
    let mut km = Keymap::new();
    km.load_layer(
        nv_keymap::Layer::Default,
        Keymap::default_macos_json(),
        &|_| true,
    );
    km
}

fn context(ed: &Editor) -> ContextKeys {
    let mut ctx = ContextKeys::new();
    for key in ["editorTextFocus", "editorFocus", "textInputFocus"] {
        ctx.set_bool(key, true);
    }
    ctx.set_bool(
        "editorHasSelection",
        ed.selections().ranges().iter().any(|r| !r.is_empty()),
    );
    ctx.set_bool("editorHasMultipleSelections", ed.selections().len() > 1);
    ctx.set("editorLangId", ed.language().id);
    ctx.set_bool("editorReadonly", ed.options.read_only);
    ctx
}

/// Space-separated key names, e.g. "cmd+d cmd+d x". Returns the commands the keys resolved
/// to that are not editor commands (the shell runs those).
fn keys(ed: &mut Editor, km: &Keymap, script: &str) -> Vec<String> {
    let us = KeyboardLayout::us();
    let mut deferred = Vec::new();
    for chord in parse_key_sequence(script).unwrap() {
        match km.resolve(&[], &chord, &context(ed)) {
            Resolution::Match { command, args } => {
                if !ed.run(&command, &args).unwrap() {
                    assert!(find_command(&command).is_none());
                    deferred.push(command);
                }
            }
            Resolution::NoMatch if chord.key == "enter" => {
                ed.run("type", &Args(serde_json::json!({"text": "\n"})))
                    .unwrap();
            }
            Resolution::NoMatch if chord.key.chars().count() == 1 && !chord.cmd && !chord.ctrl => {
                // What the key types on a US keyboard: shift+9 is "(".
                let key = us.keys().iter().find(|k| k.value == chord.key);
                let text = match (chord.shift, key) {
                    (true, Some(k)) => k.with_shift.clone(),
                    (true, None) => chord.key.to_uppercase(),
                    (false, _) => chord.key.clone(),
                };
                ed.run("type", &Args(serde_json::json!({ "text": text })))
                    .unwrap();
            }
            other => panic!("{chord} resolved to {other:?}"),
        }
    }
    deferred
}

fn check(before: &str, script: &str, after: &str) {
    let km = keymap();
    let mut ed = editor_with(before, Some("rust"), EditorOptions::default());
    let deferred = keys(&mut ed, &km, script);
    assert_eq!(marked(&ed), after, "keys {script:?} on {before:?}");
    assert!(deferred.is_empty(), "keys {script:?} ran {deferred:?}");
}

#[test]
fn workbench_bindings_are_deferred_to_the_shell_not_dropped() {
    let km = keymap();
    let mut ed = editor_with("a|", Some("rust"), EditorOptions::default());
    assert_eq!(
        keys(&mut ed, &km, "cmd+p x"),
        vec!["workbench.action.quickOpen"]
    );
    assert_eq!(marked(&ed), "ax|");
}

#[test]
fn arrow_keys_and_modifiers_hit_the_right_commands() {
    check("ab|c", "left", "a|bc");
    check("ab|c", "shift+left", "a«|b»c");
    check("foo bar|", "alt+left", "foo |bar");
    check("|foo bar", "alt+right", "foo| bar");
    check("|foo bar", "shift+alt+right", "«foo|» bar");
    check("a\nb|", "cmd+up", "|a\nb");
    check("  a|", "cmd+left", "  |a");
    check("a|b", "cmd+right", "ab|");
    check("a|\nb", "down", "a\nb|");
}

#[test]
fn editing_keys() {
    check("ab|", "backspace", "a|");
    check("a|b", "delete", "a|");
    check("foo bar|", "alt+backspace", "foo |");
    check("ab|cd", "cmd+backspace", "|cd");
    check("|x", "tab", "    |x");
    check("    |x", "shift+tab", "|x");
    check("fn a() {|}", "enter", "fn a() {\n    |\n}");
    check("a|b", "cmd+enter", "ab\n|");
    check("a|b", "shift+cmd+enter", "|\nab");
}

#[test]
fn line_keys() {
    check("a|\nb", "alt+down", "b\na|");
    check("a\nb|", "alt+up", "b|\na");
    check("a|", "shift+alt+down", "a\na|");
    check("a|\nb", "shift+cmd+k", "b|");
    check("a|", "cmd+]", "    a|");
    check("    a|", "cmd+[", "a|");
    check("a|", "cmd+/", "// a|");
}

#[test]
fn selection_and_history_keys() {
    check("a|b", "cmd+a", "«ab|»");
    check("x| x", "cmd+d cmd+d y", "y‖ y|");
    check("a|\nb", "alt+cmd+down", "a‖\nb|");
    check("«a|»b", "escape", "a|b");
    check("x| x", "shift+cmd+l", "«x‖» «x|»");
    check("a|b|", "escape", "ab|");
    check("|ab", "right right cmd+u", "a|b");
    check("|", "a b cmd+z", "|");
    check("|", "a cmd+z shift+cmd+z", "a|");
}

#[test]
fn shifted_printable_keys_type_and_auto_close() {
    check("f|", "shift+9", "f(|)");
    check("|", "[ x ]", "[x]|");
}
