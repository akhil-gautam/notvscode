use nv_settings::Settings;
use nv_terminal::{DEFAULT_COMMANDS_TO_SKIP_SHELL, KeybindingMatch, SkipShell};

#[test]
fn default_list_has_vs_code_commands() {
    assert_eq!(DEFAULT_COMMANDS_TO_SKIP_SHELL.len(), 180);
    let s = SkipShell::default();
    for id in [
        "workbench.action.quickOpen",
        "workbench.action.showCommands",
        "workbench.action.terminal.toggleTerminal",
        "workbench.action.togglePanel",
        "workbench.action.terminal.focusNext",
    ] {
        assert!(s.skips(id), "{id}");
    }
    assert!(!s.skips("editor.action.clipboardCopyAction"));
    let mut seen = std::collections::HashSet::new();
    for id in DEFAULT_COMMANDS_TO_SKIP_SHELL {
        assert!(seen.insert(id), "{id} listed twice");
    }
}

#[test]
fn setting_adds_and_removes() {
    let s = SkipShell::new(
        &[
            "-workbench.action.quickOpen".into(),
            "editor.action.clipboardCopyAction".into(),
        ],
        true,
        false,
    );
    assert!(!s.skips("workbench.action.quickOpen"));
    assert!(s.skips("editor.action.clipboardCopyAction"));
    assert!(s.skips("workbench.action.showCommands"));
}

#[test]
fn from_settings_reads_the_terminal_settings() {
    let settings = Settings::default();
    assert_eq!(
        SkipShell::from_settings(&settings.terminal),
        SkipShell::default()
    );
}

#[test]
fn workbench_rule() {
    use KeybindingMatch::*;
    let s = SkipShell::default();
    let quick_open = Command("workbench.action.quickOpen");
    let other = Command("editor.action.selectAll");
    // In chord mode every key belongs to the workbench.
    assert!(s.workbench_handles(NoMatch, true, false, false));
    // A chord start (cmd+k) goes to the workbench, Escape never starts one.
    assert!(s.workbench_handles(MoreChordsNeeded, false, false, true));
    assert!(!s.workbench_handles(MoreChordsNeeded, false, true, false));
    // Skip-shell commands and any cmd binding go to the workbench.
    assert!(s.workbench_handles(quick_open, false, false, false));
    assert!(s.workbench_handles(other, false, false, true));
    // Other ctrl bindings (ctrl+a is selectAll in the editor) reach the shell.
    assert!(!s.workbench_handles(other, false, false, false));
    assert!(!s.workbench_handles(NoMatch, false, false, false));

    let no_chords = SkipShell::new(&[], false, false);
    assert!(!no_chords.workbench_handles(MoreChordsNeeded, false, false, true));
    let to_shell = SkipShell::new(&[], true, true);
    assert!(!to_shell.workbench_handles(quick_open, false, false, true));
    assert!(to_shell.workbench_handles(MoreChordsNeeded, false, false, true));
}
