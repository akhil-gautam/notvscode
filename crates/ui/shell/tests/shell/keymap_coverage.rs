//! Golden classification of VS Code's default macOS keymap: every command id is implemented
//! (registered) or deferred, and every `when` key is implemented (set by the app) or
//! deferred. Implementing a command or key changes the golden file, so the change is
//! reviewed; a stale entry cannot survive.
//!
//! Regenerate after an intended change:
//!     NV_BLESS=1 cargo test -p nv_shell --test shell keymap_coverage
use crate::support;

use gpui::TestAppContext;
use nv_keymap::{Keymap, WhenExpr};
use nv_shell::{CONTEXT_KEYS, Commands};
use std::collections::BTreeSet;

const GOLDEN: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/keymap-coverage.txt"
);

/// `(command, when)` of every default entry. An entry without a string `command` would
/// escape classification, so it fails the test instead of being skipped.
fn default_entries() -> Vec<(String, Option<String>)> {
    let json = nv_jsonc::strip_comments(Keymap::default_macos_json());
    let entries: Vec<serde_json::Value> = serde_json::from_str(&json).expect("keymap is JSON");
    let (named, unnamed): (Vec<_>, Vec<_>) = entries
        .iter()
        .partition(|e| e.get("command").and_then(|c| c.as_str()).is_some());
    assert!(
        unnamed.is_empty(),
        "{} default keymap entries have no string command: {unnamed:#?}",
        unnamed.len()
    );
    named
        .iter()
        .map(|e| {
            let command = e["command"].as_str().unwrap_or_default();
            let when = e.get("when").and_then(|w| w.as_str()).map(str::to_string);
            (command.trim_start_matches('-').to_string(), when)
        })
        .collect()
}

fn classify(registered: &dyn Fn(&str) -> bool) -> String {
    let entries = default_entries();
    let commands: BTreeSet<&str> = entries.iter().map(|(c, _)| c.as_str()).collect();
    let mut keys = BTreeSet::new();
    let mut unparsable = BTreeSet::new();
    for (_, when) in &entries {
        let Some(when) = when else { continue };
        match WhenExpr::parse(when) {
            Ok(expr) => keys.extend(expr.keys().into_iter().map(str::to_string)),
            Err(_) => {
                unparsable.insert(when.clone());
            }
        }
    }
    let (done, todo): (Vec<&str>, Vec<&str>) = commands.iter().partition(|c| registered(c));
    let (kdone, ktodo): (Vec<&String>, Vec<&String>) = keys
        .iter()
        .partition(|k| CONTEXT_KEYS.contains(&k.as_str()));
    let mut out = format!(
        "# VS Code 1.139.1 default macOS keymap coverage. Regenerate:\n\
         #     NV_BLESS=1 cargo test -p nv_shell --test shell keymap_coverage\n\
         # commands: {} implemented, {} deferred\n\
         # when keys: {} implemented, {} deferred\n",
        done.len(),
        todo.len(),
        kdone.len(),
        ktodo.len()
    );
    for c in done {
        out += &format!("implemented {c}\n");
    }
    for c in todo {
        out += &format!("deferred {c}\n");
    }
    for k in kdone {
        out += &format!("when-implemented {k}\n");
    }
    for k in ktodo {
        out += &format!("when-deferred {k}\n");
    }
    for w in unparsable {
        out += &format!("when-unparsable {w}\n");
    }
    out
}

#[gpui::test]
fn every_default_command_and_when_key_is_classified(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    let actual = cx.update(|cx| {
        let reg = &cx.global::<Commands>().0;
        classify(&|id| reg.contains(id))
    });
    assert!(!actual.contains("when-unparsable"), "every `when` parses");
    if std::env::var_os("NV_BLESS").is_some() {
        std::fs::write(GOLDEN, &actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(GOLDEN).unwrap_or_default();
    if expected != actual {
        let exp: BTreeSet<&str> = expected.lines().collect();
        let act: BTreeSet<&str> = actual.lines().collect();
        let gone: Vec<_> = exp.difference(&act).collect();
        let new: Vec<_> = act.difference(&exp).collect();
        panic!(
            "keymap coverage changed; review and re-bless with NV_BLESS=1.\n\
             stale lines: {gone:#?}\nnew lines: {new:#?}"
        );
    }
}

#[gpui::test]
fn context_keys_lists_exactly_the_keys_the_app_sets(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let p = h.file("a.rs", "fn a() {}\n");
    h.open(cx, &p);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    // Palette open: the window keys; palette closed, editor focused: the editor keys too.
    let mut set: BTreeSet<String> = h.context(cx).iter().map(|(k, _)| k.to_string()).collect();
    cx.simulate_keystrokes(h.any, "escape");
    set.extend(h.context(cx).iter().map(|(k, _)| k.to_string()));
    // The chat's session, input and tool-confirmation keys exist only while the chat has focus.
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.chat.focusInput", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    set.extend(h.context(cx).iter().map(|(k, _)| k.to_string()));
    // The Source Control input's scoped keys exist only while it has focus (Ctrl+Shift+G
    // focuses it, with a repository open).
    support::git::init_repo(&h.dir);
    support::git::open_folder(&h, cx, &h.dir);
    h.window
        .update(cx, |wb, window, cx| wb.show_scm(window, cx))
        .unwrap();
    cx.run_until_parked();
    set.extend(h.context(cx).iter().map(|(k, _)| k.to_string()));
    // A custom editor's id exists only while one shows (the Markdown preview).
    let readme = h.file("a.md", "# A\n");
    h.open(cx, &readme);
    cx.simulate_keystrokes(h.any, "shift-cmd-v");
    set.extend(h.context(cx).iter().map(|(k, _)| k.to_string()));
    // Only several extensions that format the same file turn this on.
    set.insert("editorHasMultipleDocumentFormattingProvider".into());
    let listed: BTreeSet<String> = CONTEXT_KEYS.iter().map(|k| k.to_string()).collect();
    assert_eq!(set, listed);
}

#[test]
fn the_two_new_context_keys_are_in_the_keymap_fixture() {
    // `editorPartMultipleEditorGroups` and `editorPartMaximizedEditorGroup` are set by the app
    // and read by default bindings (Toggle Maximize Editor Group, the title items).
    let golden = std::fs::read_to_string(GOLDEN).unwrap();
    for key in [
        "editorPartMultipleEditorGroups",
        "editorPartMaximizedEditorGroup",
    ] {
        assert!(CONTEXT_KEYS.contains(&key), "{key} is not a context key");
        assert!(
            golden
                .lines()
                .any(|l| l == format!("when-implemented {key}")),
            "{key} is not in the golden's implemented keys"
        );
        assert!(
            !golden.lines().any(|l| l == format!("when-deferred {key}")),
            "{key} is still deferred"
        );
    }
}
