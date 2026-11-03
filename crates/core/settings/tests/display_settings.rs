//! The display settings: folding, wrapping, sticky scroll, rulers, cursor and highlights.
use nv_settings::{
    CursorStyle, DisplaySettings, FoldingStrategy, IndentSize, LineNumbers, MatchBrackets,
    MinimapAutohide, MinimapSide, MinimapSize, RenderFinalNewline, RenderLineHighlight, Ruler,
    SelectedTextMatchMode, SettingsStore, ShowFoldingControls, StickyModel, StickyScrollSettings,
    WordBreak, WrappingIndent, WrappingStrategy,
};

fn with_user(text: &str) -> DisplaySettings {
    let mut store = SettingsStore::new();
    store.set_user(Some(text)).expect("valid settings");
    store.settings().editor.display.clone()
}

#[test]
fn defaults_are_vs_codes() {
    let expected = DisplaySettings {
        folding: true,
        folding_strategy: FoldingStrategy::Auto,
        folding_highlight: true,
        folding_imports_by_default: false,
        folding_maximum_regions: 5000,
        unfold_on_click_after_end_of_line: false,
        show_folding_controls: ShowFoldingControls::Mouseover,
        wrapping_indent: WrappingIndent::Same,
        wrapping_strategy: WrappingStrategy::Simple,
        word_break: WordBreak::Normal,
        sticky_scroll: StickyScrollSettings {
            enabled: true,
            max_line_count: 5,
            default_model: StickyModel::Outline,
            scroll_with_editor: true,
        },
        line_numbers: LineNumbers::On,
        rulers: Vec::new(),
        cursor_style: CursorStyle::Line,
        cursor_width: 0,
        render_line_highlight: RenderLineHighlight::Line,
        render_line_highlight_only_when_focus: false,
        render_control_characters: true,
        match_brackets: MatchBrackets::Always,
        selection_highlight: true,
        selection_highlight_max_length: 200,
        selection_highlight_multiline: false,
        large_file_optimizations: true,
        mouse_wheel_zoom: false,
        minimap_side: MinimapSide::Right,
        minimap_size: MinimapSize::Proportional,
        minimap_autohide: MinimapAutohide::None,
        word_wrap_indicator: false,
        selected_text_match_mode: SelectedTextMatchMode::FindOptions,
        render_final_newline: RenderFinalNewline::Dimmed,
        overview_ruler_border: true,
        hide_cursor_in_overview_ruler: false,
        indent_size: IndentSize::TabSize,
        scroll_beyond_last_line: true,
    };
    assert_eq!(SettingsStore::new().settings().editor.display, expected);
    assert_eq!(SettingsStore::new().settings().problems, 0);
}

#[test]
fn a_user_layer_overrides_and_clamps() {
    let d = with_user(
        r#"{
            "editor.foldingMaximumRegions": 3,
            "editor.stickyScroll.maxLineCount": 99,
            "editor.cursorWidth": -4,
            "editor.foldingStrategy": "indentation",
            "editor.lineNumbers": "relative"
        }"#,
    );
    assert_eq!(d.folding_maximum_regions, 10);
    assert_eq!(d.sticky_scroll.max_line_count, 20);
    assert_eq!(d.cursor_width, 0);
    assert_eq!(d.folding_strategy, FoldingStrategy::Indentation);
    assert_eq!(d.line_numbers, LineNumbers::Relative);
}

#[test]
fn wrong_types_fall_back() {
    let d = with_user(
        r#"{"editor.rulers": "x", "editor.folding": 1, "editor.matchBrackets": "sometimes"}"#,
    );
    assert_eq!(d.rulers, Vec::new());
    assert!(d.folding);
    assert_eq!(d.match_brackets, MatchBrackets::Always);
}

#[test]
fn rulers_accept_numbers_and_objects_and_sort() {
    let d =
        with_user(r##"{"editor.rulers": [80, {"column": 50, "color": "#ff0000"}, -3, 99999]}"##);
    let ruler = |column, color: Option<&str>| Ruler {
        column,
        color: color.map(str::to_string),
    };
    assert_eq!(
        d.rulers,
        [
            ruler(0, None),
            ruler(50, Some("#ff0000")),
            ruler(80, None),
            ruler(10000, None)
        ]
    );
    // Entries of other types are skipped.
    let d = with_user(r#"{"editor.rulers": [72, "x", null, true]}"#);
    assert_eq!(d.rulers, [ruler(72, None)]);
}

#[test]
fn language_overrides_apply() {
    let mut store = SettingsStore::new();
    store
        .set_user(Some(r#"{"[markdown]": {"editor.wrappingIndent": "none"}}"#))
        .expect("valid settings");
    assert_eq!(
        store
            .for_language("markdown")
            .editor
            .display
            .wrapping_indent,
        WrappingIndent::None
    );
    assert_eq!(
        store.for_language("rust").editor.display.wrapping_indent,
        WrappingIndent::Same
    );
}

#[test]
fn has_language_override_sees_only_a_block_that_names_the_key() {
    // `inspect(key, {overrideIdentifier})` lists the language only when a block for it
    // sets the key (the Source Control input reads `[scminput]` this way).
    let mut store = SettingsStore::new();
    store
        .set_user(Some(
            r#"{"editor.rulers": [80], "[scminput]": {"editor.rulers": [50]}}"#,
        ))
        .expect("valid settings");
    assert!(store.has_language_override("scminput", "editor.rulers"));
    assert!(!store.has_language_override("scminput", "editor.wordWrap"));
    assert!(!store.has_language_override("markdown", "editor.rulers"));
    // The default `[git-commit]` block counts too.
    assert!(store.has_language_override("git-commit", "editor.rulers"));
}

#[test]
fn the_remaining_keys_parse_and_fall_back() {
    let d = with_user(
        r#"{
            "editor.renderFinalNewline": "off",
            "editor.selectedTextMatchMode": "caseSensitive",
            "editor.wordWrapIndicator": true,
            "editor.overviewRulerBorder": false,
            "editor.hideCursorInOverviewRuler": true
        }"#,
    );
    assert_eq!(d.render_final_newline, RenderFinalNewline::Off);
    assert_eq!(
        d.selected_text_match_mode,
        SelectedTextMatchMode::CaseSensitive
    );
    assert!(d.word_wrap_indicator);
    assert!(!d.overview_ruler_border);
    assert!(d.hide_cursor_in_overview_ruler);

    let d = with_user(
        r#"{"editor.renderFinalNewline": 3, "editor.selectedTextMatchMode": "x", "editor.wordWrapIndicator": "yes"}"#,
    );
    assert_eq!(d.render_final_newline, RenderFinalNewline::Dimmed);
    assert_eq!(
        d.selected_text_match_mode,
        SelectedTextMatchMode::FindOptions
    );
    assert!(!d.word_wrap_indicator);
}

#[test]
fn git_commit_keeps_its_rulers() {
    // The default `[git-commit]` block (the language id is `git-commit`).
    let store = SettingsStore::new();
    let ruler = |column| Ruler {
        column,
        color: None,
    };
    assert_eq!(
        store.for_language("git-commit").editor.display.rulers,
        [ruler(50), ruler(72)]
    );
    assert!(store.for_language("rust").editor.display.rulers.is_empty());
}

#[test]
fn minimap_and_sticky_scroll_keys_sit_beside_the_existing_minimap_keys() {
    let d = with_user(
        r#"{
            "editor.minimap.side": "left",
            "editor.minimap.size": "fit",
            "editor.minimap.autohide": "scroll",
            "editor.stickyScroll.defaultModel": "indentationModel",
            "editor.stickyScroll.enabled": false
        }"#,
    );
    assert_eq!(d.minimap_side, MinimapSide::Left);
    assert_eq!(d.minimap_size, MinimapSize::Fit);
    assert_eq!(d.minimap_autohide, MinimapAutohide::Scroll);
    assert_eq!(d.sticky_scroll.default_model, StickyModel::Indentation);
    assert!(!d.sticky_scroll.enabled);
    let store = SettingsStore::new();
    assert!(store.settings().editor.minimap.enabled);
}

#[test]
fn an_unknown_line_numbers_value_is_off_like_vs_code() {
    assert_eq!(
        with_user(r#"{"editor.lineNumbers": "sometimes"}"#).line_numbers,
        LineNumbers::Off
    );
    assert_eq!(
        with_user(r#"{"editor.lineNumbers": "interval"}"#).line_numbers,
        LineNumbers::Interval
    );
}

#[test]
fn indent_size_is_tab_size_or_a_column_count() {
    let size = |text: &str| with_user(text).indent_size;
    assert_eq!(
        size(r#"{ "editor.indentSize": "tabSize" }"#),
        IndentSize::TabSize
    );
    assert_eq!(
        size(r#"{ "editor.indentSize": 2 }"#),
        IndentSize::Columns(2)
    );
    assert_eq!(
        size(r#"{ "editor.indentSize": 3.9 }"#),
        IndentSize::Columns(3)
    );
    // Below the schema's minimum, or any other string or type: the default.
    assert_eq!(size(r#"{ "editor.indentSize": 0 }"#), IndentSize::TabSize);
    assert_eq!(
        size(r#"{ "editor.indentSize": "wide" }"#),
        IndentSize::TabSize
    );
    assert_eq!(
        size(r#"{ "editor.indentSize": true }"#),
        IndentSize::TabSize
    );
}

#[test]
fn scroll_beyond_last_line_defaults_to_on_and_reads_a_boolean() {
    assert!(with_user("{}").scroll_beyond_last_line);
    assert!(!with_user(r#"{ "editor.scrollBeyondLastLine": false }"#).scroll_beyond_last_line);
    assert!(with_user(r#"{ "editor.scrollBeyondLastLine": "no" }"#).scroll_beyond_last_line);
}
