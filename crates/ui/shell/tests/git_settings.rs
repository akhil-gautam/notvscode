//! The `git.*` settings as nv_scm reads them (the one adapter over the app's settings), and
//! the process-wide ones: `git.useIntegratedAskPass` and `git.useEditorAsCommitInput` decide
//! what every git process gets in its environment. The askpass gate is process-wide, and any
//! window that applies its settings resets it, so this is its own test binary with one test
//! (in the shared `shell` binary a concurrent test would flip the gate under the assertions).
#[path = "shell/support/mod.rs"]
mod support;

use nv_scm::Autofetch;
use support::setup;

fn keys() -> Vec<&'static str> {
    nv_git::askpass::env().into_iter().map(|(k, _)| k).collect()
}

fn apply(h: &support::Harness, cx: &mut gpui::TestAppContext, json: &str) {
    h.window
        .update(cx, |wb, window, cx| {
            wb.settings.set_user(Some(json)).unwrap();
            wb.apply_settings(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn the_adapter_reads_git_settings_and_the_askpass_follows_them(cx: &mut gpui::TestAppContext) {
    let h = setup(cx);
    let read =
        |cx: &mut gpui::TestAppContext| h.window.update(cx, |wb, _, _| wb.git_settings()).unwrap();
    // Defaults are VS Code's.
    let s = read(cx);
    assert!(s.confirm_sync && s.pull_tags && s.use_integrated_ask_pass);
    assert!(s.show_action_button.commit && s.show_action_button.publish);
    assert_eq!(keys().len(), 4);

    apply(
        &h,
        cx,
        r#"{
            "git.confirmSync": false,
            "git.autofetch": "all",
            "git.autofetchPeriod": 60,
            "git.showActionButton": { "publish": false, "sync": 3 },
            "git.commandsToLog": ["fetch", 3, "push"],
            "git.pullTags": "yes",
            "git.defaultCloneDirectory": "/work",
            "git.useIntegratedAskPass": false
        }"#,
    );
    let s = read(cx);
    assert!(!s.confirm_sync);
    assert_eq!(s.autofetch, Autofetch::All);
    assert_eq!(s.autofetch_period_secs, 60);
    // An object of booleans: the non-boolean entry is ignored (so its button stays on).
    assert!(s.show_action_button.commit && !s.show_action_button.publish);
    assert!(s.show_action_button.sync);
    assert_eq!(s.commands_to_log, ["fetch", "push"]);
    // A string where a boolean belongs is no value: the default stays.
    assert!(s.pull_tags);
    assert_eq!(s.default_clone_directory.as_deref(), Some("/work"));
    // The askpass half is off, the editor half still on.
    assert_eq!(keys(), ["GIT_EDITOR"]);

    apply(&h, cx, r#"{ "git.useEditorAsCommitInput": false }"#);
    assert_eq!(
        keys(),
        ["GIT_ASKPASS", "SSH_ASKPASS", "SSH_ASKPASS_REQUIRE"]
    );
    apply(&h, cx, "{}");
    assert_eq!(keys().len(), 4);
}
