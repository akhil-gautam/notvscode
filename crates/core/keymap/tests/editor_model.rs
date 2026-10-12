use nv_keymap::edit::{
    EditError, add_keybinding, edit_keybinding, remove_keybinding, reset_keybinding,
};
use nv_keymap::editor_model::{EditorModel, KeybindingRow, Show, Sort, Source, highlight_spans};
use nv_keymap::{Keymap, Layer};

const DEFAULTS: &str = r#"[
  { "key": "shift+cmd+p", "command": "workbench.action.showCommands" },
  { "key": "cmd+b", "command": "workbench.action.toggleSidebarVisibility" },
  { "key": "escape", "command": "editor.action.cancel", "when": "editorTextFocus" },
  { "key": "cmd+k cmd+s", "command": "workbench.action.openGlobalKeybindings" }
]"#;

fn commands() -> Vec<(String, String, String)> {
    [
        ("workbench.action.showCommands", "Show All Commands", "View"),
        (
            "workbench.action.toggleSidebarVisibility",
            "Toggle Primary Side Bar Visibility",
            "View",
        ),
        ("editor.action.cancel", "Cancel", ""),
        (
            "workbench.action.openGlobalKeybindings",
            "Open Keyboard Shortcuts",
            "Preferences",
        ),
        ("my.unbound", "Do Something", "Test"),
    ]
    .iter()
    .map(|(i, t, c)| (i.to_string(), c.to_string(), t.to_string()))
    .collect()
}

fn defaults() -> Keymap {
    let mut km = Keymap::new();
    km.load_layer(Layer::Default, DEFAULTS, &|_| true);
    km
}

fn model(user: &str) -> EditorModel {
    EditorModel::new(&defaults(), user, &commands())
}

fn row(m: &EditorModel, command: &str) -> KeybindingRow {
    m.rows("", Sort::Alphabetical, Show::All)
        .into_iter()
        .find(|r| r.command == command)
        .unwrap_or_else(|| panic!("no row for {command}"))
}

#[test]
fn default_rules_become_system_rows_and_user_rules_user_rows() {
    let m = model(r#"[ { "key": "cmd+j", "command": "my.unbound", "when": "editorFocus" } ]"#);
    let rows = m.rows("", Sort::Alphabetical, Show::All);
    assert_eq!(rows.len(), 5);
    let cancel = row(&m, "editor.action.cancel");
    assert_eq!(cancel.source, Source::System);
    assert!(cancel.is_default);
    assert_eq!(cancel.key.as_deref(), Some("escape"));
    assert_eq!(cancel.when.as_deref(), Some("editorTextFocus"));
    let mine = row(&m, "my.unbound");
    assert_eq!(mine.source, Source::User);
    assert!(!mine.is_default);
    assert_eq!(mine.user_index, Some(0));
    assert_eq!(mine.key.as_deref(), Some("cmd+j"));
    assert_eq!(mine.title, "Do Something");
    assert_eq!(mine.category, "Test");
}

#[test]
fn a_user_minus_entry_removes_the_default_binding_from_the_bound_rows_and_the_command_shows_unassigned()
 {
    let m =
        model(r#"[ { "key": "cmd+b", "command": "-workbench.action.toggleSidebarVisibility" } ]"#);
    let r = row(&m, "workbench.action.toggleSidebarVisibility");
    assert_eq!(r.key, None);
    // It had a default rule, so it is not a "default" row: Reset restores the key.
    assert!(!r.is_default);
    assert_eq!(m.rows("", Sort::Alphabetical, Show::All).len(), 5);
    // The removal's own entry is not a row.
    assert!(
        m.rows("", Sort::Alphabetical, Show::All)
            .iter()
            .all(|r| !r.command.starts_with('-'))
    );
}

#[test]
fn commands_without_keys_are_listed_as_unassigned() {
    let m = model("");
    let r = row(&m, "my.unbound");
    assert_eq!(r.key, None);
    assert_eq!(r.when, None);
    assert_eq!(r.source, Source::System);
}

#[test]
fn search_matches_id_title_key_when_and_source() {
    let m = model(r#"[ { "key": "cmd+j", "command": "my.unbound", "when": "editorFocus" } ]"#);
    let ids = |q: &str| -> Vec<String> {
        m.rows(q, Sort::Alphabetical, Show::All)
            .into_iter()
            .map(|r| r.command)
            .collect()
    };
    assert_eq!(ids("showcommands"), ["workbench.action.showCommands"]);
    assert_eq!(ids("do something"), ["my.unbound"]);
    assert_eq!(
        ids("sidebar visibility"),
        ["workbench.action.toggleSidebarVisibility"]
    );
    assert_eq!(ids("cmd+j"), ["my.unbound"]);
    assert_eq!(ids("editorTextFocus"), ["editor.action.cancel"]);
    assert_eq!(ids("user"), ["my.unbound"]);
    assert_eq!(ids("system").len(), 4);
    assert!(ids("zzzz").is_empty());
}

#[test]
fn a_quoted_chord_searches_by_keybinding() {
    let m = model("");
    let ids: Vec<_> = m
        .rows("\"cmd+k cmd+s\"", Sort::Alphabetical, Show::All)
        .into_iter()
        .map(|r| r.command)
        .collect();
    assert_eq!(ids, ["workbench.action.openGlobalKeybindings"]);
    // `cmd+k` alone is not that chord.
    assert!(
        m.rows("\"cmd+k\"", Sort::Alphabetical, Show::All)
            .is_empty()
    );
    // A chord spelled differently parses to the same sequence.
    assert_eq!(m.rows("\"Cmd+B\"", Sort::Alphabetical, Show::All).len(), 1);
}

#[test]
fn alphabetical_and_precedence_order() {
    let m = model(r#"[ { "key": "cmd+j", "command": "my.unbound" } ]"#);
    let alpha: Vec<_> = m
        .rows("", Sort::Alphabetical, Show::All)
        .into_iter()
        .map(|r| r.command)
        .collect();
    assert_eq!(
        alpha,
        [
            "editor.action.cancel",
            "workbench.action.openGlobalKeybindings", // Preferences: ...
            "my.unbound",                             // Test: ...
            "workbench.action.showCommands",
            "workbench.action.toggleSidebarVisibility",
        ]
    );
    let prec: Vec<_> = m
        .rows("", Sort::Precedence, Show::All)
        .into_iter()
        .map(|r| r.command)
        .collect();
    // The user rule first, then the defaults from the last-defined down.
    assert_eq!(
        prec,
        [
            "my.unbound",
            "workbench.action.openGlobalKeybindings",
            "editor.action.cancel",
            "workbench.action.toggleSidebarVisibility",
            "workbench.action.showCommands",
        ]
    );
    assert_eq!(m.rows("", Sort::Alphabetical, Show::UserOnly).len(), 1);
    assert_eq!(m.rows("", Sort::Alphabetical, Show::DefaultOnly).len(), 4);
}

/// The bundle's `compareKeybindingData`: rows with a keybinding first, then rows whose command
/// has a label, then the label; for the same command a user row before the default one.
#[test]
fn alphabetical_sort_is_the_bundles_compare_keybinding_data() {
    let m = model(
        r#"[
        { "key": "cmd+9", "command": "zz.unknown" },
        { "key": "cmd+8", "command": "editor.action.cancel", "when": "editorTextFocus" }
    ]"#,
    );
    let rows = m.rows("", Sort::Alphabetical, Show::All);
    let order: Vec<(String, Option<String>)> = rows
        .iter()
        .map(|r| (r.command.clone(), r.key.clone()))
        .collect();
    let s = |c: &str, k: Option<&str>| (c.to_string(), k.map(str::to_string));
    assert_eq!(
        order,
        [
            // Bound and labelled, by label ("Cancel" ...), the user's row before the default.
            s("editor.action.cancel", Some("cmd+8")),
            s("editor.action.cancel", Some("escape")),
            s(
                "workbench.action.openGlobalKeybindings",
                Some("cmd+k cmd+s")
            ),
            s("workbench.action.showCommands", Some("shift+cmd+p")),
            s("workbench.action.toggleSidebarVisibility", Some("cmd+b")),
            // Bound, but no label: after every labelled row.
            s("zz.unknown", Some("cmd+9")),
            // Unassigned come after every bound row, whatever their label ("Test: Do ...").
            s("my.unbound", None),
        ]
    );
}

#[test]
fn conflicts_lists_every_row_with_the_same_key() {
    let m = model(r#"[ { "key": "escape", "command": "my.unbound" } ]"#);
    let conflicts = m.conflicts("escape");
    let mut ids: Vec<_> = conflicts.iter().map(|r| r.command.as_str()).collect();
    ids.sort();
    assert_eq!(ids, ["editor.action.cancel", "my.unbound"]);
    assert!(m.conflicts("cmd+9").is_empty());
}

#[test]
fn status_strings_are_the_bundles() {
    let m = model("");
    assert_eq!(
        m.status(3, Sort::Alphabetical),
        "Showing 3 Keybindings in alphabetical order"
    );
    assert_eq!(
        m.status(3, Sort::Precedence),
        "Showing 3 Keybindings in precedence order"
    );
}

#[test]
fn highlight_spans_are_returned_for_matches() {
    assert_eq!(
        highlight_spans("Show All Commands", "all com"),
        vec![5..8, 9..12]
    );
    assert_eq!(
        highlight_spans("abc", ""),
        Vec::<std::ops::Range<usize>>::new()
    );
    assert_eq!(highlight_spans("cmd+k cmd+s", "cmd"), vec![0..3, 6..9]);
}

#[test]
fn any_text_builds_a_model_without_panicking() {
    for text in [
        "",
        "{",
        "[ 1, 2, null ]",
        r#"[ { "key": 5, "command": [] } ]"#,
        r#"[ { "key": "cmd+", "command": "x" } ]"#,
        "\u{feff}[ // c\n]",
        "[ { \"key\": \"a\"",
        "\0\0",
    ] {
        let m = model(text);
        let _ = m.rows("", Sort::Precedence, Show::All);
    }
}

// The edits.

fn load(text: &str) -> (Keymap, usize) {
    let mut km = Keymap::new();
    km.load_layer(Layer::Default, DEFAULTS, &|_| true);
    let r = km.load_layer(Layer::User, text, &|_| true);
    (km, r.loaded)
}

#[test]
fn add_appends_key_command_and_when() {
    let out = add_keybinding("[\n]", "cmd+j", "my.unbound", Some("editorFocus")).unwrap();
    assert_eq!(
        out,
        "[\n    {\n        \"key\": \"cmd+j\",\n        \"command\": \"my.unbound\",\n        \"when\": \"editorFocus\"\n    }\n]"
    );
    let out = add_keybinding("[\n]", "cmd+j", "my.unbound", None).unwrap();
    assert!(!out.contains("when"), "{out}");
    let out = add_keybinding("[\n]", "cmd+j", "my.unbound", Some("  ")).unwrap();
    assert!(!out.contains("when"), "{out}");
}

#[test]
fn edit_changes_the_user_entry_in_place() {
    let text =
        "[\n    {\n        \"key\": \"cmd+j\",\n        \"command\": \"my.unbound\"\n    }\n]";
    let m = model(text);
    let r = row(&m, "my.unbound");
    let out = edit_keybinding(text, &r, "cmd+l", Some("editorFocus")).unwrap();
    assert_eq!(
        out,
        "[\n    {\n        \"key\": \"cmd+l\",\n        \"command\": \"my.unbound\",\n        \"when\": \"editorFocus\"\n    }\n]"
    );
}

#[test]
fn edit_a_default_appends_the_new_entry_and_the_minus_entry_once() {
    let m = model("[\n]");
    let r = row(&m, "workbench.action.toggleSidebarVisibility");
    let once = edit_keybinding("[\n]", &r, "cmd+shift+b", None).unwrap();
    assert!(once.contains("\"key\": \"cmd+shift+b\""), "{once}");
    assert!(
        once.contains("\"command\": \"-workbench.action.toggleSidebarVisibility\""),
        "{once}"
    );
    assert!(once.contains("\"key\": \"cmd+b\""), "{once}");
    // Editing the same default row again does not add the minus entry a second time.
    let twice = edit_keybinding(&once, &r, "cmd+alt+b", None).unwrap();
    assert_eq!(
        twice
            .matches("-workbench.action.toggleSidebarVisibility")
            .count(),
        1,
        "{twice}"
    );
    assert!(twice.contains("cmd+alt+b"));
}

#[test]
fn remove_a_default_appends_the_minus_entry() {
    let m = model("[\n]");
    let r = row(&m, "editor.action.cancel");
    let out = remove_keybinding("[\n]", &r).unwrap();
    assert_eq!(
        out,
        "[\n    {\n        \"key\": \"escape\",\n        \"command\": \"-editor.action.cancel\",\n        \"when\": \"editorTextFocus\"\n    }\n]"
    );
    let m2 = model(&out);
    assert_eq!(row(&m2, "editor.action.cancel").key, None);
}

#[test]
fn remove_a_user_entry_deletes_it() {
    let text = "[\n    { \"key\": \"cmd+j\", \"command\": \"my.unbound\" },\n    { \"key\": \"cmd+l\", \"command\": \"x.y\" }\n]";
    let m = model(text);
    let out = remove_keybinding(text, &row(&m, "my.unbound")).unwrap();
    // `withFormatting` lays out the line the deletion left (C4 M-9).
    assert_eq!(
        out,
        "[\n    {\n        \"key\": \"cmd+l\",\n        \"command\": \"x.y\"\n    }\n]"
    );
}

#[test]
fn reset_a_user_entry_deletes_it_and_its_minus_entries() {
    let text = "[\n    { \"key\": \"cmd+j\", \"command\": \"workbench.action.showCommands\" },\n    { \"key\": \"shift+cmd+p\", \"command\": \"-workbench.action.showCommands\" },\n    { \"key\": \"cmd+l\", \"command\": \"x.y\" }\n]";
    let m = model(text);
    let user_row = m
        .rows("", Sort::Alphabetical, Show::UserOnly)
        .into_iter()
        .find(|r| r.command == "workbench.action.showCommands")
        .unwrap();
    let out = reset_keybinding(text, &user_row).unwrap();
    // `withFormatting` lays out the line the deletion left (C4 M-9).
    assert_eq!(
        out,
        "[\n    {\n        \"key\": \"cmd+l\",\n        \"command\": \"x.y\"\n    }\n]"
    );
}

#[test]
fn reset_a_default_changes_nothing() {
    let text = "[\n    { \"key\": \"cmd+l\", \"command\": \"x.y\" }\n]";
    let m = model(text);
    let r = row(&m, "editor.action.cancel");
    assert_eq!(reset_keybinding(text, &r).unwrap(), text);
}

#[test]
fn edits_to_a_file_that_is_not_an_array_report_not_an_array_and_change_nothing() {
    let m = model("");
    let r = row(&m, "editor.action.cancel");
    for text in ["{ \"a\": 1 }", "\"x\"", "42"] {
        assert_eq!(
            add_keybinding(text, "a", "b", None),
            Err(EditError::NotAnArray)
        );
        assert_eq!(
            edit_keybinding(text, &r, "a", None),
            Err(EditError::NotAnArray)
        );
        assert_eq!(remove_keybinding(text, &r), Err(EditError::NotAnArray));
    }
    assert!(matches!(
        add_keybinding("[ { \"key\": ", "a", "b", None),
        Err(EditError::Invalid(_))
    ));
    assert!(matches!(
        add_keybinding("[ /* open", "a", "b", None),
        Err(EditError::Invalid(_))
    ));
}

#[test]
fn the_written_file_loads_back_into_the_same_effective_keymap() {
    let m = model("[\n]");
    let r = row(&m, "workbench.action.toggleSidebarVisibility");
    let text = edit_keybinding("// c\n[\n]", &r, "cmd+shift+b", Some("editorFocus")).unwrap();
    let (km, loaded) = load(&text);
    assert_eq!(loaded, 1);
    let ctx = {
        let mut c = nv_keymap::ContextKeys::new();
        c.set_bool("editorFocus", true);
        c
    };
    let chord = nv_keymap::parse_key_sequence("cmd+shift+b")
        .unwrap()
        .remove(0);
    assert!(matches!(
        km.resolve(&[], &chord, &ctx),
        nv_keymap::Resolution::Match { command, .. } if command == "workbench.action.toggleSidebarVisibility"
    ));
    // The old default key no longer reaches the command.
    let old = nv_keymap::parse_key_sequence("cmd+b").unwrap().remove(0);
    assert_eq!(km.resolve(&[], &old, &ctx), nv_keymap::Resolution::NoMatch);
}

#[test]
fn the_source_filter_is_split_from_the_query() {
    use nv_keymap::editor_model::{Show, split_source_filter};
    assert_eq!(split_source_filter("@source:user"), (Show::UserOnly, ""));
    assert_eq!(
        split_source_filter("@source:system toggle"),
        (Show::DefaultOnly, "toggle")
    );
    assert_eq!(split_source_filter("toggle"), (Show::All, "toggle"));
    assert_eq!(split_source_filter("\"cmd+j\""), (Show::All, "\"cmd+j\""));
}
