//! The files, window and startup settings: defaults, validation, scopes and trust.
use nv_settings::{
    ConfirmBeforeClose, EolSetting, FormatOnSaveMode, HotExit, Layer, NewWindowDimensions,
    OnOffDefault, SaveConflictResolution, Settings, SettingsStore, StartupEditor, schema,
};
use serde_json::json;

/// Every key this task adds a reader for.
const NEW_KEYS: &[&str] = &[
    "files.trimTrailingWhitespace",
    "files.trimTrailingWhitespaceInRegexAndStrings",
    "files.insertFinalNewline",
    "files.trimFinalNewlines",
    "files.encoding",
    "files.autoGuessEncoding",
    "files.candidateGuessEncodings",
    "files.saveConflictResolution",
    "files.restoreUndoStack",
    "files.participants.timeout",
    "files.hotExit",
    "files.defaultLanguage",
    "window.newWindowDimensions",
    "window.openFoldersInNewWindow",
    "window.openFilesInNewWindow",
    "window.confirmBeforeClose",
    "window.openWithoutArgumentsInNewWindow",
    "editor.formatOnSaveMode",
    "workbench.startupEditor",
];

fn store(user: &str) -> SettingsStore {
    let mut s = SettingsStore::new();
    s.set_user(Some(user)).unwrap();
    s
}

#[test]
fn every_new_key_defaults_to_the_bundles_value() {
    let s = Settings::default();
    let f = &s.files;
    let table: Vec<(&str, bool)> = vec![
        ("files.trimTrailingWhitespace", !f.trim_trailing_whitespace),
        (
            "files.trimTrailingWhitespaceInRegexAndStrings",
            f.trim_trailing_whitespace_in_regex_and_strings,
        ),
        ("files.insertFinalNewline", !f.insert_final_newline),
        ("files.trimFinalNewlines", !f.trim_final_newlines),
        ("files.encoding", f.encoding == "utf8"),
        ("files.autoGuessEncoding", !f.auto_guess_encoding),
        (
            "files.candidateGuessEncodings",
            f.candidate_guess_encodings.is_empty(),
        ),
        ("files.eol", f.eol == EolSetting::Auto),
        (
            "files.saveConflictResolution",
            f.save_conflict_resolution == SaveConflictResolution::AskUser,
        ),
        ("files.restoreUndoStack", f.restore_undo_stack),
        (
            "files.participants.timeout",
            f.participants_timeout_ms == 60000,
        ),
        ("files.hotExit", f.hot_exit == HotExit::OnExit),
        ("files.defaultLanguage", f.default_language.is_empty()),
        ("window.restoreFullscreen", !s.window.restore_fullscreen),
        (
            "window.newWindowDimensions",
            s.window.new_window_dimensions == NewWindowDimensions::Default,
        ),
        (
            "window.openFoldersInNewWindow",
            s.window.open_folders_in_new_window == OnOffDefault::Default,
        ),
        (
            "window.openFilesInNewWindow",
            s.window.open_files_in_new_window == OnOffDefault::Off,
        ),
        // The bundle's default on desktop is "never": `Gt&&!iye()?"keyboardOnly":"never"` with
        // `Gt` = isWeb (WB offset 6085922).
        (
            "window.confirmBeforeClose",
            s.window.confirm_before_close == ConfirmBeforeClose::Never,
        ),
        (
            "window.openWithoutArgumentsInNewWindow",
            !s.window.open_without_arguments_in_new_window,
        ),
        (
            "editor.formatOnSaveMode",
            s.format_on_save_mode == FormatOnSaveMode::File,
        ),
        (
            "workbench.startupEditor",
            s.startup_editor == StartupEditor::WelcomePage,
        ),
        (
            "workbench.editor.restoreViewState",
            s.workbench.restore_view_state,
        ),
        ("workbench.tips.enabled", s.workbench.tips_enabled),
        (
            "workbench.commandPalette.history",
            s.workbench.command_palette_history == 50,
        ),
        (
            "workbench.commandPalette.preserveInput",
            !s.workbench.command_palette_preserve_input,
        ),
        (
            "workbench.editor.restoreEditors",
            s.workbench.restore_editors,
        ),
    ];
    for (key, ok) in table {
        assert!(ok, "{key}");
    }
    assert_eq!(s.problems, 0);
}

#[test]
fn an_invalid_value_falls_back_and_counts_a_problem() {
    for key in [
        "files.eol",
        "files.saveConflictResolution",
        "files.hotExit",
        "files.encoding",
        "window.newWindowDimensions",
        "window.openFoldersInNewWindow",
        "window.openFilesInNewWindow",
        "window.confirmBeforeClose",
        "window.openWithoutArgumentsInNewWindow",
        "editor.formatOnSaveMode",
        "workbench.startupEditor",
    ] {
        let s = store(&format!("{{ \"{key}\": \"bogus\" }}"));
        assert_eq!(s.settings().problems, 1, "{key}");
        assert_eq!(
            Settings::default().files,
            s.settings().files,
            "{key}: falls back to the default"
        );
        let defaults = Settings::default();
        assert_eq!(defaults.window, s.settings().window, "{key}");
        assert_eq!(
            defaults.format_on_save_mode,
            s.settings().format_on_save_mode
        );
        assert_eq!(defaults.startup_editor, s.settings().startup_editor);
    }
    // A number where a boolean goes.
    let s = store(r#"{ "files.insertFinalNewline": 3 }"#);
    assert_eq!(s.settings().problems, 1);
    assert!(!s.settings().files.insert_final_newline);
}

#[test]
fn valid_values_are_read() {
    let s = store(
        r#"{ "files.hotExit": "off", "window.confirmBeforeClose": "always",
             "window.openWithoutArgumentsInNewWindow": "on", "files.eol": "\r\n",
             "workbench.startupEditor": "terminal", "editor.formatOnSaveMode": "modifications",
             "files.encoding": "utf16le", "files.participants.timeout": 5 }"#,
    );
    let s = s.settings();
    assert_eq!(s.files.hot_exit, HotExit::Off);
    assert_eq!(s.window.confirm_before_close, ConfirmBeforeClose::Always);
    assert!(s.window.open_without_arguments_in_new_window);
    assert_eq!(s.files.eol, EolSetting::CrLf);
    assert_eq!(s.startup_editor, StartupEditor::Terminal);
    assert_eq!(s.format_on_save_mode, FormatOnSaveMode::Modifications);
    assert_eq!(s.files.encoding, "utf16le");
    assert_eq!(s.files.participants_timeout_ms, 5);
    assert_eq!(s.problems, 0);
}

#[test]
fn language_overrides_apply_to_files_settings_only_where_the_scope_allows() {
    let s = store(
        r#"{ "[go]": { "files.insertFinalNewline": true, "window.restoreWindows": "none",
                       "files.restoreUndoStack": false, "files.hotExit": "off",
                       "workbench.startupEditor": "none" } }"#,
    );
    let plain = s.settings().clone();
    let go = s.for_language("go");
    assert!(!plain.files.insert_final_newline);
    assert!(
        go.files.insert_final_newline,
        "scope 6 follows the language"
    );
    assert_eq!(go.window, plain.window, "window.* is application scope");
    assert_eq!(
        go.files.hot_exit, plain.files.hot_exit,
        "files.hotExit is application scope"
    );
    assert_eq!(
        go.files.restore_undo_stack, plain.files.restore_undo_stack,
        "scope 4"
    );
    assert_eq!(go.startup_editor, plain.startup_editor, "scope 5");
    // The default `[makefile]`-style blocks reach `files` too.
    let layer = Layer::parse(r#"{ "[makefile]": { "files.insertFinalNewline": true } }"#).unwrap();
    let make = Settings::from_layers(&[&Layer::defaults(), &layer], Some("makefile"));
    assert!(make.files.insert_final_newline);
    // What the readers treat as language-overridable is what the bundle says.
    for key in NEW_KEYS {
        let scope = schema::get(key).unwrap().scope;
        let overridable = matches!(
            *key,
            "files.trimTrailingWhitespace"
                | "files.trimTrailingWhitespaceInRegexAndStrings"
                | "files.insertFinalNewline"
                | "files.trimFinalNewlines"
                | "files.encoding"
                | "files.autoGuessEncoding"
                | "files.candidateGuessEncodings"
                | "files.saveConflictResolution"
                | "editor.formatOnSaveMode"
        );
        assert_eq!(scope == 6, overridable, "{key} has scope {scope}");
    }
}

#[test]
fn candidate_guess_encodings_accepts_only_strings() {
    let s = store(r#"{ "files.candidateGuessEncodings": [1, "utf8", null] }"#);
    assert_eq!(s.settings().files.candidate_guess_encodings, ["utf8"]);
    assert_eq!(s.settings().problems, 1);
    let s = store(r#"{ "files.candidateGuessEncodings": "utf8" }"#);
    assert!(s.settings().files.candidate_guess_encodings.is_empty());
    assert_eq!(s.settings().problems, 1);
}

#[test]
fn every_key_in_the_lists_is_in_implemented_and_the_schema() {
    for key in NEW_KEYS
        .iter()
        .chain(&["files.eol", "window.restoreFullscreen"])
    {
        let spec = schema::get(key).unwrap_or_else(|| panic!("{key} is not in the schema"));
        assert!(spec.implemented, "{key}");
        assert!(!spec.default.is_null() || *key == "files.cwd", "{key}");
    }
}

#[test]
fn files_hot_exit_in_a_workspace_file_is_ignored() {
    let mut s = SettingsStore::new();
    s.set_workspace_trusted(true);
    s.set_workspace(Some(
        r#"{ "files.hotExit": "off", "window.confirmBeforeClose": "always",
             "window.newWindowDimensions": "maximized" }"#,
    ))
    .unwrap();
    assert_eq!(s.settings().files.hot_exit, HotExit::OnExit);
    assert_eq!(s.settings().window, Settings::default().window);
    assert_eq!(s.value("files.hotExit"), Some(json!("onExit")));
}

/// Every implemented key is either unrestricted (a workspace may set it), restricted (a
/// workspace sets it only when trusted) or application scope (never from a workspace).
#[test]
fn a_restricted_or_application_key_from_an_untrusted_workspace_is_never_applied() {
    let mut checked = 0;
    for spec in schema::implemented() {
        // `allowInUntrustedWorkspace` is restricted in the bundle but user-only here.
        let application = matches!(spec.scope, 1..=3)
            || spec.key == "terminal.integrated.allowInUntrustedWorkspace";
        if !application && !spec.restricted {
            continue;
        }
        let workspace = format!("{{ {:?}: \"__from_the_workspace__\" }}", spec.key);
        for trusted in [false, true] {
            let mut s = SettingsStore::new();
            s.set_workspace_trusted(trusted);
            s.set_workspace(Some(&workspace)).unwrap();
            let applied = s.value(&spec.key) == Some(json!("__from_the_workspace__"));
            let expected = !application && trusted;
            assert_eq!(applied, expected, "{} trusted={trusted}", spec.key);
        }
        // The nested spelling says the same.
        let nested = {
            let mut value = json!("__from_the_workspace__");
            for part in spec.key.rsplit('.') {
                value = json!({ part: value });
            }
            value.to_string()
        };
        let mut s = SettingsStore::new();
        s.set_workspace(Some(&nested)).unwrap();
        assert_ne!(
            s.value(&spec.key),
            Some(json!("__from_the_workspace__")),
            "{} (nested, untrusted)",
            spec.key
        );
        checked += 1;
    }
    assert!(
        checked >= 5,
        "{checked} restricted or application keys are implemented"
    );
}
