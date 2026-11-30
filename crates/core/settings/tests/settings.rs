use nv_settings::{
    AutoSave, CursorBlinking, Eol, ExcludeValue, Layer, RenderWhitespace, Settings, SettingsError,
    SettingsStore, WordWrap,
};
use serde_json::json;

/// Exclude patterns, sorted (their order carries no meaning).
fn globs(list: &[(String, ExcludeValue)]) -> Vec<&str> {
    let mut v: Vec<&str> = list.iter().map(|(g, _)| g.as_str()).collect();
    v.sort_unstable();
    v
}

#[test]
fn defaults_are_vs_code_macos_defaults() {
    let s = Settings::default();
    assert_eq!(
        s.editor.font_family,
        "Menlo, Monaco, 'Courier New', monospace"
    );
    assert_eq!(s.editor.font_size, 12.0);
    // lineHeight 0 → round(1.5 × fontSize) on macOS.
    assert_eq!(s.editor.line_height, 18.0);
    assert_eq!(s.editor.tab_size, 4);
    assert!(s.editor.insert_spaces);
    assert!(s.editor.detect_indentation);
    assert_eq!(s.editor.word_wrap, WordWrap::Off);
    assert_eq!(s.editor.word_wrap_column, 80);
    assert!(s.editor.minimap.enabled);
    assert!(s.editor.minimap.render_characters);
    assert_eq!(s.editor.minimap.max_column, 120);
    assert_eq!(s.editor.minimap.scale, 1);
    assert_eq!(s.editor.render_whitespace, RenderWhitespace::Selection);
    assert_eq!(s.editor.cursor_blinking, CursorBlinking::Blink);
    assert!(!s.editor.format_on_save);
    let q = &s.editor.suggest;
    assert_eq!(
        (
            q.quick_other,
            q.quick_comments,
            q.quick_strings,
            q.quick_delay
        ),
        (true, false, false, 10)
    );
    let hv = &s.editor.hover;
    assert_eq!(
        (hv.enabled, hv.delay, hv.sticky, hv.hiding_delay, hv.above),
        (true, 300, true, 300, true)
    );
    assert!(s.editor.parameter_hints.enabled && s.editor.parameter_hints.cycle);
    assert_eq!(s.editor.lightbulb, nv_settings::Lightbulb::OnCode);
    assert!(s.editor.code_action_headers);
    assert!(s.editor.occurrences_highlight);
    assert_eq!(s.editor.occurrences_highlight_delay, 0);
    assert_eq!(
        s.editor.semantic_highlighting,
        nv_settings::SemanticHighlighting::ConfiguredByTheme
    );
    assert!(
        q.on_trigger_characters
            && q.accept_on_enter == nv_settings::AcceptOnEnter::On
            && !q.replace
    );
    assert!(q.accept_on_commit_character);
    assert!(q.filter_graceful && q.match_on_word_start_only);
    assert_eq!(s.workbench.color_theme, "Dark 2026");
    assert_eq!(s.workbench.icon_theme.as_deref(), Some("vs-seti"));
    assert_eq!(s.files.auto_save, AutoSave::Off);
    assert_eq!(s.files.auto_save_delay, 1000);
    // `files.refactoring.autoSave` and `git.promptToSaveFilesBeforeCommit` (1.140.0).
    assert!(s.files.refactoring_auto_save);
    assert_eq!(
        s.git.prompt_to_save_files_before_commit,
        nv_settings::PromptToSave::Always
    );
    assert_eq!(s.files.eol, Eol::Auto);
    assert_eq!(
        globs(&s.files.exclude),
        [
            "**/.DS_Store",
            "**/.git",
            "**/.hg",
            "**/.jj",
            "**/.svn",
            "**/Thumbs.db"
        ]
    );
    assert_eq!(
        globs(&s.search.exclude),
        ["**/*.code-search", "**/bower_components", "**/node_modules"]
    );
    assert!(s.search.use_ignore_files);
    assert!(!s.explorer.exclude_git_ignore);
    // VS Code's `files.watcherExclude` default (1.140.0).
    assert_eq!(
        globs(&s.files.watcher_exclude),
        [
            "*/.git/objects/**",
            "*/.git/subtree-cache/**",
            "*/.hg/store/**",
            ".git/objects/**",
            ".git/subtree-cache/**",
            ".hg/store/**"
        ]
    );
    assert!(s.diff_editor.render_side_by_side);
    assert!(s.diff_editor.ignore_trim_whitespace);
}

#[test]
fn user_settings_parse_as_jsonc_with_dotted_or_nested_keys() {
    let mut store = SettingsStore::new();
    store
        .set_user(Some(
            r#"{
            // comment
            "editor.fontSize": 14,
            "editor": { "tabSize": 2, },
            "workbench.colorTheme": "Light 2026",
            /* block */
        }"#,
        ))
        .unwrap();
    let s = store.settings();
    assert_eq!(s.editor.font_size, 14.0);
    assert_eq!(s.editor.line_height, 21.0);
    assert_eq!(s.editor.tab_size, 2);
    assert_eq!(s.workbench.color_theme, "Light 2026");
    // Untouched keys keep their defaults.
    assert!(s.editor.insert_spaces);
}

#[test]
fn workspace_overrides_user_overrides_default() {
    let mut store = SettingsStore::new();
    store
        .set_user(Some(
            r#"{"editor.tabSize": 2, "editor.insertSpaces": false}"#,
        ))
        .unwrap();
    store
        .set_workspace(Some(r#"{"editor.tabSize": 8}"#))
        .unwrap();
    let s = store.settings();
    assert_eq!(s.editor.tab_size, 8);
    assert!(!s.editor.insert_spaces);
    store.set_workspace(None).unwrap();
    assert_eq!(store.settings().editor.tab_size, 2);
}

#[test]
fn object_settings_merge_across_layers_like_vs_code() {
    // VS Code merges object values key by key: adding a pattern keeps the defaults, and a
    // default is turned off with `false`.
    let mut store = SettingsStore::new();
    store
        .set_user(Some(
            r#"{"files.exclude": {"**/target": true, "**/.git": false}}"#,
        ))
        .unwrap();
    let active: Vec<(String, ExcludeValue)> = store
        .settings()
        .files
        .exclude
        .iter()
        .filter(|(_, v)| v.is_active())
        .cloned()
        .collect();
    assert_eq!(
        globs(&active),
        [
            "**/.DS_Store",
            "**/.hg",
            "**/.jj",
            "**/.svn",
            "**/Thumbs.db",
            "**/target"
        ]
    );
}

#[test]
fn sibling_when_clauses_are_kept() {
    let mut store = SettingsStore::new();
    store
        .set_user(Some(
            r#"{"files.exclude": {"**/*.js": {"when": "$(basename).ts"}}}"#,
        ))
        .unwrap();
    let ex = &store.settings().files.exclude;
    let (_, v) = ex.iter().find(|(g, _)| g == "**/*.js").unwrap();
    assert_eq!(v.when(), Some("$(basename).ts"));
    assert!(v.is_active());
}

#[test]
fn language_overrides_win_over_every_layer() {
    let mut store = SettingsStore::new();
    store
        .set_user(Some(r#"{"[rust]": {"editor.tabSize": 4}, "[markdown][plaintext]": {"editor.wordWrap": "on"}}"#))
        .unwrap();
    store
        .set_workspace(Some(r#"{"editor.tabSize": 2}"#))
        .unwrap();
    assert_eq!(store.settings().editor.tab_size, 2);
    assert_eq!(store.for_language("rust").editor.tab_size, 4);
    assert_eq!(
        store.for_language("markdown").editor.word_wrap,
        WordWrap::On
    );
    assert_eq!(
        store.for_language("plaintext").editor.word_wrap,
        WordWrap::On
    );
    assert_eq!(store.for_language("python").editor.word_wrap, WordWrap::Off);
}

#[test]
fn default_language_overrides_are_vs_code_configuration_defaults() {
    let mut store = SettingsStore::new();
    // `[markdown]` from markdown-language-features: wordWrap on, and like VS Code it beats
    // a plain user value.
    assert_eq!(
        store.for_language("markdown").editor.word_wrap,
        WordWrap::On
    );
    store
        .set_user(Some(r#"{"editor.wordWrap": "off", "editor.tabSize": 8}"#))
        .unwrap();
    assert_eq!(
        store.for_language("markdown").editor.word_wrap,
        WordWrap::On
    );
    assert_eq!(store.settings().editor.word_wrap, WordWrap::Off);
    // Core and extension defaults: go and makefile use tabs, yaml two spaces, shell LF.
    assert!(!store.for_language("go").editor.insert_spaces);
    assert!(!store.for_language("makefile").editor.insert_spaces);
    let yaml = store.for_language("yaml").editor.clone();
    assert_eq!((yaml.tab_size, yaml.insert_spaces), (2, true));
    assert_eq!(store.for_language("shellscript").files.eol, Eol::Lf);
    assert_eq!(store.for_language("prompt").editor.tab_size, 2);
    assert_eq!(store.for_language("rust").editor.tab_size, 8);
    // A user `[markdown]` block still wins over the default one.
    store
        .set_user(Some(r#"{"[markdown]": {"editor.wordWrap": "bounded"}}"#))
        .unwrap();
    assert_eq!(
        store.for_language("markdown").editor.word_wrap,
        WordWrap::Bounded
    );
}

#[test]
fn a_broken_file_keeps_the_last_good_layer() {
    let mut store = SettingsStore::new();
    store.set_user(Some(r#"{"editor.fontSize": 16}"#)).unwrap();
    let err = store.set_user(Some(r#"{"editor.fontSize": "#)).unwrap_err();
    assert!(matches!(err, SettingsError::Json { .. }), "{err:?}");
    assert_eq!(store.settings().editor.font_size, 16.0);
    let err = store.set_user(Some("[1, 2]")).unwrap_err();
    assert_eq!(err, SettingsError::NotAnObject);
    assert_eq!(store.settings().editor.font_size, 16.0);
}

#[test]
fn wrong_types_and_out_of_range_values_fall_back_or_clamp() {
    let layer = Layer::parse(
        r#"{
        "editor.fontSize": "big",
        "editor.tabSize": 0,
        "editor.lineHeight": 1.2,
        "editor.wordWrap": "sideways",
        "editor.minimap.enabled": 1,
        "files.autoSave": "afterDelay",
        "files.eol": "\r\n"
    }"#,
    )
    .unwrap();
    let s = Settings::from_layers(&[&Layer::defaults(), &layer], None);
    assert_eq!(s.editor.font_size, 12.0);
    assert_eq!(s.editor.tab_size, 1);
    // A line height below 8 is a multiple of the font size.
    assert_eq!(s.editor.line_height, 14.0);
    assert_eq!(s.editor.word_wrap, WordWrap::Off);
    assert!(s.editor.minimap.enabled);
    assert_eq!(s.files.auto_save, AutoSave::AfterDelay);
    assert_eq!(s.files.eol, Eol::CrLf);
    assert_eq!(s.problems, 3);
}

#[test]
fn quick_suggestions_take_a_bool_or_an_object_merged_with_the_defaults() {
    let quick = |v: serde_json::Value| {
        let layer = Layer::from_value(json!({ "editor.quickSuggestions": v })).unwrap();
        let s = Settings::from_layers(&[&Layer::defaults(), &layer], None)
            .editor
            .suggest;
        (s.quick_other, s.quick_comments, s.quick_strings)
    };
    assert_eq!(quick(json!(false)), (false, false, false));
    assert_eq!(quick(json!(true)), (true, true, true));
    assert_eq!(quick(json!({"strings": "on"})), (true, false, true));
    assert_eq!(quick(json!({"other": "inline"})), (false, false, false));
    assert_eq!(quick(json!("sometimes")), (true, false, false));
}

#[test]
fn hover_enabled_takes_on_off_or_a_bool() {
    let enabled = |v: serde_json::Value| {
        let layer = Layer::from_value(json!({ "editor.hover.enabled": v })).unwrap();
        Settings::from_layers(&[&Layer::defaults(), &layer], None)
            .editor
            .hover
            .enabled
    };
    assert!(enabled(json!("on")));
    assert!(!enabled(json!("off")));
    assert!(!enabled(json!("onKeyboardModifier")));
    assert!(!enabled(json!(false)));
    assert!(enabled(json!(true)));
    assert!(enabled(json!(7)));
}

#[test]
fn semantic_highlighting_takes_a_bool_or_configured_by_theme() {
    use nv_settings::SemanticHighlighting;
    let parse = |v: serde_json::Value| {
        let layer = Layer::from_value(json!({ "editor.semanticHighlighting.enabled": v })).unwrap();
        Settings::from_layers(&[&Layer::defaults(), &layer], None)
            .editor
            .semantic_highlighting
    };
    assert_eq!(parse(json!(true)), SemanticHighlighting::On);
    assert_eq!(parse(json!(false)), SemanticHighlighting::Off);
    assert_eq!(parse(json!("on")), SemanticHighlighting::ConfiguredByTheme);
    assert!(parse(json!(true)).enabled(false));
    assert!(!parse(json!(false)).enabled(true));
    assert!(SemanticHighlighting::ConfiguredByTheme.enabled(true));
    assert!(!SemanticHighlighting::ConfiguredByTheme.enabled(false));
}

#[test]
fn line_height_follows_vs_code_font_info() {
    let s = |v: serde_json::Value| {
        let layer = Layer::from_value(v).unwrap();
        Settings::from_layers(&[&Layer::defaults(), &layer], None).editor
    };
    assert_eq!(s(json!({"editor.fontSize": 13})).line_height, 20.0); // round(19.5)
    assert_eq!(s(json!({"editor.lineHeight": 24})).line_height, 24.0);
    assert_eq!(s(json!({"editor.lineHeight": 2})).line_height, 24.0);
    assert_eq!(s(json!({"editor.fontSize": 200})).font_size, 100.0);
    assert_eq!(s(json!({"editor.fontSize": 1})).font_size, 6.0);
    // VS Code `EditorFontSize.validate`: 0 means the default size, not the minimum.
    assert_eq!(s(json!({"editor.fontSize": 0})).font_size, 12.0);
    assert_eq!(s(json!({"editor.fontSize": 0})).line_height, 18.0);
    assert_eq!(s(json!({"editor.fontSize": -3})).font_size, 6.0);
    // Clamped up to the 8px minimum.
    assert_eq!(
        s(json!({"editor.fontSize": 6, "editor.lineHeight": 1})).line_height,
        8.0
    );
}

#[test]
fn raw_values_are_readable_by_key() {
    let mut store = SettingsStore::new();
    store.set_user(Some(r#"{"my.ext.flag": true}"#)).unwrap();
    assert_eq!(store.value("my.ext.flag"), Some(json!(true)));
    assert_eq!(store.value("editor.fontSize"), Some(json!(12)));
    assert_eq!(store.value("editor.nope"), None);
}

#[test]
fn settings_files_live_where_vs_code_users_expect() {
    let root = std::path::Path::new("/work/proj");
    assert_eq!(
        nv_settings::workspace_settings_path(root),
        std::path::Path::new("/work/proj/.vscode/settings.json")
    );
    let user = nv_settings::user_settings_path().unwrap();
    assert!(user.ends_with("Library/Application Support/notvscode/settings.json"));
}

/// `workbench.editor.preventPinnedEditorClose` ships in the default layer as
/// `keyboardAndMouse`; a user layer overrides it.
#[test]
fn prevent_pinned_editor_close_defaults_to_keyboard_and_mouse() {
    let key = concat!("workbench.editor.", "preventPinnedEditorClose");
    let mut store = SettingsStore::new();
    assert_eq!(store.value(key), Some(json!("keyboardAndMouse")));
    store
        .set_user(Some(&format!(r#"{{"{key}": "never"}}"#)))
        .expect("valid user settings");
    assert_eq!(store.value(key), Some(json!("never")));
}

/// `explorer.autoReveal`, `search.searchOnTypeDebouncePeriod` and
/// `workbench.editor.enablePreview` are typed settings with VS Code's defaults.
#[test]
fn reveal_debounce_and_preview_settings_are_typed() {
    use nv_settings::AutoReveal;
    let s = Settings::default();
    assert_eq!(s.explorer.auto_reveal, AutoReveal::On);
    assert_eq!(s.search.search_on_type_debounce_period, 300);
    assert!(s.workbench.enable_preview);
    let mut store = SettingsStore::new();
    store
        .set_user(Some(
            r#"{"explorer.autoReveal": "focusNoScroll", "search.searchOnTypeDebouncePeriod": 50,
                "workbench.editor.enablePreview": false}"#,
        ))
        .unwrap();
    let s = store.settings();
    assert_eq!(s.explorer.auto_reveal, AutoReveal::FocusNoScroll);
    assert_eq!(s.search.search_on_type_debounce_period, 50);
    assert!(!s.workbench.enable_preview);
    store
        .set_user(Some(r#"{"explorer.autoReveal": false}"#))
        .unwrap();
    assert_eq!(store.settings().explorer.auto_reveal, AutoReveal::Off);
    // A bad value falls back to the default.
    store
        .set_user(Some(r#"{"explorer.autoReveal": "sometimes"}"#))
        .unwrap();
    assert_eq!(store.settings().explorer.auto_reveal, AutoReveal::On);
}

#[test]
fn accept_suggestion_on_enter_keeps_smart_apart_from_on() {
    use nv_settings::AcceptOnEnter;
    let mut store = SettingsStore::new();
    for (value, expected) in [
        ("on", AcceptOnEnter::On),
        ("smart", AcceptOnEnter::Smart),
        ("off", AcceptOnEnter::Off),
    ] {
        store
            .set_user(Some(&format!(
                r#"{{"editor.acceptSuggestionOnEnter": "{value}"}}"#
            )))
            .unwrap();
        assert_eq!(store.settings().editor.suggest.accept_on_enter, expected);
    }
}

#[test]
fn the_restore_settings_have_the_bundles_defaults_and_scopes() {
    use nv_settings::RestoreWindows;
    let defaults = SettingsStore::new();
    let s = defaults.settings();
    assert_eq!(s.window.restore_windows, RestoreWindows::All);
    assert!(!s.window.restore_fullscreen);
    assert!(s.workbench.restore_editors);
    assert!(s.workbench.restore_view_state);
    // The window ones are application scope (user layer only); the editor ones are not.
    let mut store = SettingsStore::new();
    store
        .set_user(Some(
            r#"{"window.restoreWindows": "folders", "window.restoreFullscreen": true,
                "workbench.editor.restoreEditors": false}"#,
        ))
        .unwrap();
    assert_eq!(
        store.settings().window.restore_windows,
        RestoreWindows::Folders
    );
    assert!(store.settings().window.restore_fullscreen);
    assert!(!store.settings().workbench.restore_editors);
    store
        .set_workspace(Some(
            r#"{"window.restoreWindows": "none", "workbench.editor.restoreEditors": true}"#,
        ))
        .unwrap();
    store.set_workspace_trusted(true);
    assert_eq!(
        store.settings().window.restore_windows,
        RestoreWindows::Folders
    );
    assert!(store.settings().workbench.restore_editors);
    // An unknown member is the default, and every member parses.
    for (text, want) in [
        ("preserve", RestoreWindows::Preserve),
        ("all", RestoreWindows::All),
        ("folders", RestoreWindows::Folders),
        ("one", RestoreWindows::One),
        ("none", RestoreWindows::None),
    ] {
        let mut s = SettingsStore::new();
        s.set_user(Some(&format!(r#"{{"window.restoreWindows": "{text}"}}"#)))
            .unwrap();
        assert_eq!(s.settings().window.restore_windows, want);
        assert_eq!(want.as_str(), text);
    }
    let mut s = SettingsStore::new();
    s.set_user(Some(r#"{"window.restoreWindows": "everything"}"#))
        .unwrap();
    assert_eq!(s.settings().window.restore_windows, RestoreWindows::All);
    // Git commit messages do not restore their view state.
    assert!(
        !defaults
            .for_language("git-commit")
            .workbench
            .restore_view_state
    );
    assert!(defaults.for_language("rust").workbench.restore_view_state);
}

/// C4 R2-4: an object setting keeps the file's key order (`files.associations` ties go to the
/// later key in the file): `serde_json`'s `preserve_order` is this crate's own feature, not
/// only one a dependent happens to turn on.
#[test]
fn an_object_setting_keeps_the_files_key_order() {
    let mut store = SettingsStore::new();
    store
        .set_user(Some(
            r#"{ "files.associations": { "x.??": "python", "*.ab": "rust" } }"#,
        ))
        .unwrap();
    let value = store.value("files.associations").unwrap();
    let keys: Vec<&str> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, ["x.??", "*.ab"]);
}

/// A language's settings are built once per change of the layers (final review B-5): the hot
/// paths (a pointer step, a keystroke) read them without rebuilding every typed key.
#[test]
fn language_settings_are_built_once_until_a_layer_changes() {
    let mut store = SettingsStore::new();
    store
        .set_user(Some(r#"{"[rust]": {"editor.tabSize": 3}}"#))
        .unwrap();
    let before = nv_settings::scoped_builds();
    for _ in 0..50 {
        assert_eq!(store.for_language("rust").editor.tab_size, 3);
    }
    let _ = store.for_language("go");
    assert_eq!(
        nv_settings::scoped_builds() - before,
        2,
        "one build per language"
    );
    // A change of any layer is seen at once.
    store
        .set_workspace(Some(r#"{"[rust]": {"editor.tabSize": 5}}"#))
        .unwrap();
    let before = nv_settings::scoped_builds();
    assert_eq!(store.for_language("rust").editor.tab_size, 5);
    assert_eq!(store.for_language("rust").editor.tab_size, 5);
    assert_eq!(nv_settings::scoped_builds() - before, 1);
    store.set_workspace_trusted(true);
    let before = nv_settings::scoped_builds();
    assert_eq!(store.for_language("rust").editor.tab_size, 5);
    assert_eq!(nv_settings::scoped_builds() - before, 1);
}

#[test]
fn snippet_suggest_settings() {
    use nv_settings::SnippetSuggestions;

    let mut store = SettingsStore::new();
    let d = &store.settings().editor.suggest;
    assert_eq!(d.snippet_suggestions, SnippetSuggestions::Inline);
    assert!(d.show_snippets);
    assert!(!d.snippets_prevent_quick_suggestions);

    store
        .set_user(Some(r#"{"editor.snippetSuggestions": "top"}"#))
        .unwrap();
    assert_eq!(
        store.settings().editor.suggest.snippet_suggestions,
        SnippetSuggestions::Top
    );

    store
        .set_user(Some(r#"{"editor.snippetSuggestions": "nope"}"#))
        .unwrap();
    assert_eq!(
        store.settings().editor.suggest.snippet_suggestions,
        SnippetSuggestions::Inline
    );
    assert_eq!(store.settings().problems, 1);

    store
        .set_user(Some(
            r#"{
                "editor.suggest.showSnippets": false,
                "editor.suggest.snippetsPreventQuickSuggestions": true,
                "[javascript]": { "editor.snippetSuggestions": "bottom" }
            }"#,
        ))
        .unwrap();
    assert!(!store.settings().editor.suggest.show_snippets);
    assert!(
        store
            .settings()
            .editor
            .suggest
            .snippets_prevent_quick_suggestions
    );
    assert_eq!(
        store
            .for_language("javascript")
            .editor
            .suggest
            .snippet_suggestions,
        SnippetSuggestions::Bottom
    );

    // T17-03 bundle quirk: non-boolean `snippetsPreventQuickSuggestions` falls back to
    // `filterGraceful`'s default (true).
    store
        .set_user(Some(
            r#"{"editor.suggest.snippetsPreventQuickSuggestions": "yes"}"#,
        ))
        .unwrap();
    assert!(
        store
            .settings()
            .editor
            .suggest
            .snippets_prevent_quick_suggestions
    );
}

#[test]
fn new_editor_settings_default_to_the_bundle_values() {
    let s = Settings::default();
    assert_eq!(
        s.editor.comments,
        nv_settings::CommentsSettings {
            insert_space: true,
            ignore_empty_lines: true,
        }
    );
    assert!(!s.editor.column_selection);
    assert!(s.editor.drag_and_drop);
    assert_eq!(
        s.editor.smart_select,
        nv_settings::SmartSelectSettings {
            select_leading_and_trailing_whitespace: true,
            select_subwords: true,
        }
    );
    assert_eq!(s.editor.multi_cursor_limit, 10_000);
    assert!(s.files.trim_trailing_whitespace_in_regex_and_strings);
}

#[test]
fn new_editor_settings_read_from_the_user_file() {
    let mut store = SettingsStore::new();
    store
        .set_user(Some(
            r#"{
                "editor.comments.insertSpace": false,
                "editor.comments.ignoreEmptyLines": false,
                "editor.columnSelection": true,
                "editor.dragAndDrop": false,
                "editor.smartSelect.selectLeadingAndTrailingWhitespace": false,
                "editor.smartSelect.selectSubwords": false,
                "editor.multiCursorLimit": 25,
                "files.trimTrailingWhitespaceInRegexAndStrings": false
            }"#,
        ))
        .unwrap();
    let s = store.settings();
    assert_eq!(s.problems, 0);
    assert_eq!(
        s.editor.comments,
        nv_settings::CommentsSettings {
            insert_space: false,
            ignore_empty_lines: false,
        }
    );
    assert!(s.editor.column_selection);
    assert!(!s.editor.drag_and_drop);
    assert_eq!(
        s.editor.smart_select,
        nv_settings::SmartSelectSettings {
            select_leading_and_trailing_whitespace: false,
            select_subwords: false,
        }
    );
    assert_eq!(s.editor.multi_cursor_limit, 25);
    assert!(!s.files.trim_trailing_whitespace_in_regex_and_strings);
}

#[test]
fn wrong_types_fall_back_and_count_a_problem() {
    let mut store = SettingsStore::new();
    store
        .set_user(Some(r#"{"editor.dragAndDrop": "yes"}"#))
        .unwrap();
    assert!(store.settings().editor.drag_and_drop);
    assert_eq!(store.settings().problems, 1);

    store
        .set_user(Some(r#"{"editor.multiCursorLimit": "many"}"#))
        .unwrap();
    assert_eq!(store.settings().editor.multi_cursor_limit, 10_000);
    assert_eq!(store.settings().problems, 1);

    // Clamping counts no problem.
    store
        .set_user(Some(r#"{"editor.multiCursorLimit": 0}"#))
        .unwrap();
    assert_eq!(store.settings().editor.multi_cursor_limit, 1);
    assert_eq!(store.settings().problems, 0);

    store
        .set_user(Some(r#"{"editor.multiCursorLimit": 1000000000}"#))
        .unwrap();
    assert_eq!(store.settings().editor.multi_cursor_limit, 100_000);
    assert_eq!(store.settings().problems, 0);

    // T20-04: VS Code's clampedInt (`parseInt(value, 10)`) accepts numeric strings and truncates floats.
    store
        .set_user(Some(r#"{"editor.multiCursorLimit": "25"}"#))
        .unwrap();
    assert_eq!(store.settings().editor.multi_cursor_limit, 25);
    assert_eq!(store.settings().problems, 0);

    store
        .set_user(Some(r#"{"editor.multiCursorLimit": "12abc"}"#))
        .unwrap();
    assert_eq!(store.settings().editor.multi_cursor_limit, 12);
    assert_eq!(store.settings().problems, 0);

    store
        .set_user(Some(r#"{"editor.multiCursorLimit": 1.9}"#))
        .unwrap();
    assert_eq!(store.settings().editor.multi_cursor_limit, 1);
    assert_eq!(store.settings().problems, 0);
}

#[test]
fn language_blocks_override_new_editor_settings() {
    let mut store = SettingsStore::new();
    store
        .set_user(Some(
            r#"{
                "[markdown]": {
                    "editor.comments.insertSpace": false,
                    "editor.dragAndDrop": false,
                    "editor.multiCursorLimit": 42
                }
            }"#,
        ))
        .unwrap();
    let md = store.for_language("markdown");
    let rs = store.for_language("rust");
    assert!(!md.editor.comments.insert_space);
    assert!(!md.editor.drag_and_drop);
    assert_eq!(md.editor.multi_cursor_limit, 42);
    assert!(rs.editor.comments.insert_space);
    assert!(rs.editor.drag_and_drop);
    assert_eq!(rs.editor.multi_cursor_limit, 10_000);
}

#[test]
fn auto_indent_settings_defaults_and_overrides() {
    use nv_settings::AutoIndentMode;

    let mut store = SettingsStore::new();
    let e = &store.settings().editor;
    assert_eq!(e.auto_indent, AutoIndentMode::Full);
    assert!(!e.auto_indent_on_paste);
    assert!(e.auto_indent_on_paste_within_string);
    assert!(e.trim_auto_whitespace);

    store
        .set_user(Some(
            r#"{
                "editor.autoIndent": "brackets",
                "editor.autoIndentOnPaste": true,
                "editor.autoIndentOnPasteWithinString": false,
                "editor.trimAutoWhitespace": false
            }"#,
        ))
        .unwrap();
    let e = &store.settings().editor;
    assert_eq!(e.auto_indent, AutoIndentMode::Brackets);
    assert!(e.auto_indent_on_paste);
    assert!(!e.auto_indent_on_paste_within_string);
    assert!(!e.trim_auto_whitespace);
    assert_eq!(store.settings().problems, 0);

    // Invalid enum value falls back to default and reports a problem.
    store
        .set_user(Some(r#"{"editor.autoIndent": "bogus"}"#))
        .unwrap();
    assert_eq!(store.settings().editor.auto_indent, AutoIndentMode::Full);
    assert_eq!(store.settings().problems, 1);
}
