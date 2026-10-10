//! Edits address the entry in the file as it is when the edit is written, never by the
//! position it had when the model was built (VS Code `findUserKeybindingEntryIndex`: the first
//! entry with the command and the same `when`, read from the current text).
use nv_keymap::edit::{edit_keybinding, remove_keybinding, reset_keybinding};
use nv_keymap::editor_model::{EditorModel, KeybindingRow, Show, Sort};
use nv_keymap::{Keymap, Layer};

const DEFAULTS: &str = r#"[
  { "key": "cmd+b", "command": "workbench.action.toggleSidebarVisibility" }
]"#;

const A: &str = "    { \"key\": \"cmd+1\", \"command\": \"a.a\" }";
const B: &str = "    { \"key\": \"cmd+2\", \"command\": \"b.b\" }";
const C: &str = "    { \"key\": \"cmd+3\", \"command\": \"c.c\" }";

fn file(entries: &[&str]) -> String {
    format!("[\n{}\n]", entries.join(",\n"))
}

fn row(text: &str, command: &str) -> KeybindingRow {
    let mut km = Keymap::new();
    km.load_layer(Layer::Default, DEFAULTS, &|_| true);
    let commands = vec![(
        "workbench.action.toggleSidebarVisibility".to_string(),
        "View".to_string(),
        "Toggle Primary Side Bar Visibility".to_string(),
    )];
    EditorModel::new(&km, text, &commands)
        .rows("", Sort::Alphabetical, Show::All)
        .into_iter()
        .find(|r| r.command == command)
        .unwrap()
}

#[test]
fn remove_hits_the_entry_that_is_there_now_not_the_one_at_the_old_position() {
    let row_b = row(&file(&[A, B, C]), "b.b");
    // Another window removed A: B is now first.
    assert_eq!(
        remove_keybinding(&file(&[B, C]), &row_b).unwrap(),
        file(&[C])
    );
    // Another window put a new entry first: B is now last.
    let text = file(&[C, A, B]);
    assert_eq!(remove_keybinding(&text, &row_b).unwrap(), file(&[C, A]));
}

#[test]
fn change_rewrites_the_entry_that_is_there_now() {
    let row_b = row(&file(&[A, B, C]), "b.b");
    let out = edit_keybinding(&file(&[B, C]), &row_b, "cmd+9", None).unwrap();
    let b9 = "    { \"key\": \"cmd+9\", \"command\": \"b.b\" }";
    assert_eq!(out, file(&[b9, C]));
    let out = edit_keybinding(&file(&[C, A, B]), &row_b, "cmd+9", None).unwrap();
    assert_eq!(out, file(&[C, A, b9]));
}

#[test]
fn the_when_of_the_entry_that_is_there_now_is_edited() {
    let row_b = row(&file(&[A, B, C]), "b.b");
    let out = edit_keybinding(&file(&[B, C]), &row_b, "cmd+2", Some("editorFocus")).unwrap();
    assert!(
        out.contains("\"command\": \"c.c\" }"),
        "C is untouched: {out}"
    );
    assert!(!out.contains("editorFocus\"\n    },\n    {"), "{out}");
    let json: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(json[0]["when"], "editorFocus");
    assert_eq!(
        json[1],
        serde_json::json!({ "key": "cmd+3", "command": "c.c" })
    );
}

#[test]
fn reset_deletes_the_entry_that_is_there_now_and_the_removals_of_the_command() {
    let row_b = row(&file(&[A, B, C]), "b.b");
    let minus = "    { \"key\": \"cmd+2\", \"command\": \"-b.b\" }";
    let out = reset_keybinding(&file(&[B, minus, C]), &row_b).unwrap();
    assert_eq!(out, file(&[C]));
}

#[test]
fn an_entry_that_is_gone_is_not_replaced_by_a_neighbour() {
    let row_b = row(&file(&[A, B, C]), "b.b");
    let now = file(&[A, C]);
    // Remove and Reset find nothing (the bundle's index is -1): the file is unchanged.
    assert_eq!(remove_keybinding(&now, &row_b).unwrap(), now);
    assert_eq!(reset_keybinding(&now, &row_b).unwrap(), now);
    // Change then adds the rule as a new entry (the bundle's `updateKeybinding(.., -1)`).
    let out = edit_keybinding(&now, &row_b, "cmd+9", None).unwrap();
    let json: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(json.as_array().unwrap().len(), 3);
    assert_eq!(json[0]["command"], "a.a");
    assert_eq!(json[1]["command"], "c.c");
    assert_eq!(
        json[2],
        serde_json::json!({ "key": "cmd+9", "command": "b.b" })
    );
}

/// The bundle's `doEditKeybinding` always calls `removeDefaultKeybinding` for a default row
/// with a key, also when the command already has a matching user entry that is changed in
/// place.
#[test]
fn change_on_a_default_row_with_a_matching_user_entry_still_removes_the_default_key() {
    let user =
        "    { \"key\": \"cmd+j\", \"command\": \"workbench.action.toggleSidebarVisibility\" }";
    let text = file(&[user]);
    let default_row = row(&text, "workbench.action.toggleSidebarVisibility");
    // Both the default cmd+b row and the user cmd+j row exist; pick the default one.
    let mut km = Keymap::new();
    km.load_layer(Layer::Default, DEFAULTS, &|_| true);
    let rows = EditorModel::new(&km, &text, &[]).rows("", Sort::Alphabetical, Show::All);
    let default_row = rows
        .iter()
        .find(|r| r.is_default && r.key.as_deref() == Some("cmd+b"))
        .cloned()
        .unwrap_or(default_row);
    assert!(default_row.is_default);
    let out = edit_keybinding(&text, &default_row, "cmd+shift+b", None).unwrap();
    assert_eq!(
        out,
        "[\n    { \"key\": \"cmd+shift+b\", \"command\": \"workbench.action.toggleSidebarVisibility\" },\n    {\n        \"key\": \"cmd+b\",\n        \"command\": \"-workbench.action.toggleSidebarVisibility\"\n    }\n]"
    );
}
