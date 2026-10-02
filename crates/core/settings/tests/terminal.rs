//! `terminal.integrated.*`: VS Code 1.139.1's macOS defaults, its validation and clamps, and
//! the profile and environment objects merged across layers.
use nv_settings::{
    DetectLocale, InactiveCursorStyle, SettingsStore, SplitCwd, TabsHideCondition,
    TerminalCursorStyle, TerminalProfileSetting,
};

fn terminal(user: &str) -> nv_settings::TerminalSettings {
    let mut store = SettingsStore::new();
    store.set_user(Some(user)).unwrap();
    store.settings().terminal.clone()
}

#[test]
fn defaults_are_vs_code_macos_defaults() {
    let t = SettingsStore::new().settings().terminal.clone();
    assert_eq!(t.font_family, "");
    assert_eq!(t.font_size, 12.0);
    assert_eq!(t.line_height, 1.0);
    assert_eq!(t.letter_spacing, 0.0);
    assert_eq!((t.font_weight, t.font_weight_bold), (400, 700));
    assert_eq!(t.cursor_style, TerminalCursorStyle::Block);
    assert_eq!(t.cursor_style_inactive, InactiveCursorStyle::Outline);
    assert!(!t.cursor_blinking);
    assert_eq!(t.cursor_width, 1.0);
    assert_eq!(t.scrollback, 1000);
    assert_eq!(t.default_profile, None);
    assert_eq!(t.cwd, None);
    assert!(t.env.is_empty());
    assert_eq!(t.detect_locale, DetectLocale::Auto);
    assert_eq!(t.word_separators, " ()[]{}',\"`─‘’“”|");
    assert!(!t.copy_on_selection && !t.mac_option_is_meta);
    assert_eq!(t.minimum_contrast_ratio, 4.5);
    assert!(t.draw_bold_text_in_bright_colors);
    assert_eq!(t.mouse_wheel_scroll_sensitivity, 1.0);
    assert_eq!(t.fast_scroll_sensitivity, 5.0);
    assert!(t.allow_chords && !t.send_keybindings_to_shell);
    assert!(t.commands_to_skip_shell.is_empty());
    assert!(t.hide_on_last_closed);
    // Only an array is a list (VS Code ignores other types).
    for value in [r#""my.command""#, "5", "{}"] {
        let t = terminal(&format!(
            r#"{{"terminal.integrated.commandsToSkipShell": {value}}}"#
        ));
        assert!(t.commands_to_skip_shell.is_empty(), "{value}");
    }
    assert_eq!(t.split_cwd, SplitCwd::Inherited);
    assert!(t.show_exit_alert);
    assert!(t.tabs_enabled);
    assert_eq!(t.tabs_hide_condition, TabsHideCondition::SingleTerminal);
    assert!(!t.tabs_location_left);
    assert!(!t.ignore_bracketed_paste_mode);
    assert!(!t.font_ligatures);
    assert!(terminal(r#"{"terminal.integrated.fontLigatures.enabled": true}"#).font_ligatures);
    let names: Vec<&str> = t.profiles.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["bash", "fish", "pwsh", "tmux", "zsh"]);
    assert_eq!(
        t.profile("zsh"),
        Some(&TerminalProfileSetting {
            path: vec!["zsh".into()],
            args: vec!["-l".into()],
            env: vec![],
        })
    );
    assert_eq!(t.profile("tmux").unwrap().args, Vec::<String>::new());
}

#[test]
fn values_are_clamped_and_wrong_types_fall_back() {
    let t = terminal(
        r#"{
        "terminal.integrated.fontSize": 200,
        "terminal.integrated.lineHeight": 0.5,
        "terminal.integrated.letterSpacing": -9.5,
        "terminal.integrated.fontWeight": "bold",
        "terminal.integrated.fontWeightBold": 1200,
        "terminal.integrated.cursorStyle": "line",
        "terminal.integrated.cursorStyleInactive": "sideways",
        "terminal.integrated.scrollback": "lots",
        "terminal.integrated.cursorBlinking": true
    }"#,
    );
    assert_eq!(t.font_size, 100.0);
    assert_eq!(t.line_height, 1.0);
    assert_eq!(t.letter_spacing, -5.0);
    assert_eq!((t.font_weight, t.font_weight_bold), (700, 1000));
    assert_eq!(t.cursor_style, TerminalCursorStyle::Line);
    assert_eq!(t.cursor_style_inactive, InactiveCursorStyle::Outline);
    assert_eq!(t.scrollback, 1000);
    assert!(t.cursor_blinking);
    let t =
        terminal(r#"{"terminal.integrated.fontSize": 3, "terminal.integrated.fontWeight": 350}"#);
    assert_eq!(t.font_size, 6.0);
    assert_eq!(t.font_weight, 350);
}

#[test]
fn user_profiles_merge_with_the_defaults_and_null_removes_one() {
    let t = terminal(
        r#"{
        "terminal.integrated.defaultProfile.osx": "fish",
        "terminal.integrated.profiles.osx": {
            "bash": null,
            "fish": { "path": ["/opt/homebrew/bin/fish", "fish"], "args": ["-i"], "env": { "A": "1", "B": null } },
            "custom": { "path": "/bin/sh", "args": "-e" }
        }
    }"#,
    );
    assert_eq!(t.default_profile.as_deref(), Some("fish"));
    let names: Vec<&str> = t.profiles.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["bash", "custom", "fish", "pwsh", "tmux", "zsh"]);
    assert_eq!(t.profile("bash"), None, "null removes a profile");
    assert_eq!(
        t.profile("fish"),
        Some(&TerminalProfileSetting {
            path: vec!["/opt/homebrew/bin/fish".into(), "fish".into()],
            args: vec!["-i".into()],
            env: vec![("A".into(), Some("1".into())), ("B".into(), None)],
        })
    );
    assert_eq!(t.profile("custom").unwrap().args, vec!["-e".to_string()]);
}

#[test]
fn environment_cwd_and_skip_list_are_read() {
    let t = terminal(
        r#"{
        "terminal.integrated.env.osx": { "FOO": "bar", "PAGER": null },
        "terminal.integrated.cwd": "sub",
        "terminal.integrated.commandsToSkipShell": ["-workbench.action.quickOpen", "my.command"],
        "terminal.integrated.detectLocale": "off",
        "terminal.integrated.splitCwd": "workspaceRoot",
        "terminal.integrated.tabs.hideCondition": "never",
        "terminal.integrated.tabs.location": "left"
    }"#,
    );
    assert_eq!(
        t.env,
        vec![("FOO".into(), Some("bar".into())), ("PAGER".into(), None)]
    );
    assert_eq!(t.cwd.as_deref(), Some("sub"));
    assert_eq!(
        t.commands_to_skip_shell,
        vec![
            "-workbench.action.quickOpen".to_string(),
            "my.command".to_string()
        ]
    );
    assert_eq!(t.detect_locale, DetectLocale::Off);
    assert_eq!(t.split_cwd, SplitCwd::WorkspaceRoot);
    assert_eq!(t.tabs_hide_condition, TabsHideCondition::Never);
    assert!(t.tabs_location_left);
}

/// X2-I7: `terminal.integrated.allowedLinkSchemes` and X2-M2 `enableMultiLinePasteWarning`,
/// with VS Code 1.140.0's defaults and its handling of the paste setting's old boolean form.
#[test]
fn link_schemes_and_the_multi_line_paste_warning() {
    use nv_settings::MultiLinePasteWarning;
    let t = SettingsStore::new().settings().terminal.clone();
    assert_eq!(
        t.allowed_link_schemes,
        [
            "file",
            "http",
            "https",
            "mailto",
            "vscode",
            "vscode-insiders"
        ]
    );
    assert_eq!(
        t.enable_multi_line_paste_warning,
        MultiLinePasteWarning::Auto
    );
    let t = terminal(r#"{"terminal.integrated.allowedLinkSchemes": ["https", "ssh"]}"#);
    assert_eq!(t.allowed_link_schemes, ["https", "ssh"]);
    // Only an array of strings is a list.
    let t = terminal(r#"{"terminal.integrated.allowedLinkSchemes": "ssh"}"#);
    assert_eq!(t.allowed_link_schemes.len(), 6);
    for (value, mode) in [
        (r#""always""#, MultiLinePasteWarning::Always),
        (r#""never""#, MultiLinePasteWarning::Never),
        (r#""auto""#, MultiLinePasteWarning::Auto),
        // The setting was a boolean once: `true` is `auto`, `false` is `never`.
        ("true", MultiLinePasteWarning::Auto),
        ("false", MultiLinePasteWarning::Never),
        (r#""sometimes""#, MultiLinePasteWarning::Auto),
    ] {
        let t = terminal(&format!(
            r#"{{"terminal.integrated.enableMultiLinePasteWarning": {value}}}"#
        ));
        assert_eq!(t.enable_multi_line_paste_warning, mode, "{value}");
    }
}
