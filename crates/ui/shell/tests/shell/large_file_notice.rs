//! The large-file warner: the notice text and actions, "Forcefully Enable Features" writing
//! the setting, "Don't Show Again" for the session, and the notice when a big file opens.
use crate::support;

use gpui::TestAppContext;
use nv_shell::large_file::{
    FORCE_ENABLE_COMMAND, NEVER_SHOW_AGAIN_COMMAND, NOTICE_ID, large_file_notification,
    notice_message,
};
use nv_workspace::notifications::{NotificationId, Severity};
use support::{Harness, setup};

const MESSAGE: &str = "big.log: tokenization, wrapping, folding, codelens, word highlighting and sticky scroll have been turned off for this large file in order to reduce memory usage and avoid freezing or crashing.";

fn user_settings(cx: &mut TestAppContext, h: &Harness, json: &str) -> std::path::PathBuf {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, json).unwrap();
    let p = path.clone();
    cx.update(|cx| nv_shell::load_user_settings(cx, p));
    cx.run_until_parked();
    path
}

fn notices(h: &Harness, cx: &mut TestAppContext) -> Vec<(NotificationId, Severity, String)> {
    h.window
        .update(cx, |wb, _, _| {
            wb.notifications()
                .items()
                .iter()
                .map(|n| (n.id(), n.severity(), n.text().to_string()))
                .collect()
        })
        .unwrap()
}

fn show(h: &Harness, cx: &mut TestAppContext) -> Option<NotificationId> {
    let id = h
        .window
        .update(cx, |wb, _, cx| wb.show_large_file_notice("big.log", cx))
        .unwrap();
    cx.run_until_parked();
    id
}

fn action(h: &Harness, cx: &mut TestAppContext, id: NotificationId, index: usize) {
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_notification_action(id, index, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
}

#[test]
fn the_notice_has_the_vs_code_text_and_actions() {
    assert_eq!(notice_message("big.log"), MESSAGE);
    let spec = large_file_notification("big.log");
    // The bundle's notice has no id (two files get two notices); NOTICE_ID is the key of
    // "Don't Show Again" in the storage.
    assert_eq!(spec.id, None);
    assert_eq!(NOTICE_ID, "editor.contrib.largeFileOptimizationsWarner");
    assert_eq!(spec.severity, Some(Severity::Info));
    assert_eq!(spec.message, MESSAGE);
    let labels: Vec<_> = spec
        .actions
        .primary
        .iter()
        .map(|a| a.label.as_str())
        .collect();
    assert_eq!(labels, ["Don't Show Again", "Forcefully Enable Features"]);
    assert_eq!(
        spec.actions.primary[0].command.as_deref(),
        Some(NEVER_SHOW_AGAIN_COMMAND)
    );
    assert_eq!(
        spec.actions.primary[1].command.as_deref(),
        Some(FORCE_ENABLE_COMMAND)
    );
    assert!(spec.actions.secondary.is_empty());
}

#[gpui::test]
fn force_enable_writes_the_setting_and_asks_for_a_reopen(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = user_settings(cx, &h, "{}\n");
    let id = show(&h, cx).expect("the notice shows");
    action(&h, cx, id, 1);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains(r#""editor.largeFileOptimizations": false"#),
        "{text}"
    );
    let n = notices(&h, cx);
    assert_eq!(n.len(), 1, "{n:?}");
    assert_eq!(n[0].1, Severity::Info);
    assert_eq!(
        n[0].2,
        "Please reopen file in order for this setting to take effect."
    );
}

#[gpui::test]
fn a_failed_write_is_an_error_notification(cx: &mut TestAppContext) {
    let h = setup(cx);
    // A settings file that is not valid JSON is refused rather than overwritten.
    let path = user_settings(cx, &h, "{ \"a\": \n");
    let id = show(&h, cx).expect("the notice shows");
    action(&h, cx, id, 1);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ \"a\": \n");
    // The load error of the broken file is there too; the write's own error is the new one.
    let n = notices(&h, cx);
    assert!(
        n.iter()
            .any(|(_, severity, text)| *severity == Severity::Error
                && text.starts_with("Unable to write into user settings")),
        "{n:?}"
    );
    assert!(
        n.iter()
            .all(|(_, _, text)| !text.starts_with("Please reopen"))
    );
}

#[gpui::test]
fn dont_show_again_suppresses_the_notice_for_the_session(cx: &mut TestAppContext) {
    let h = setup(cx);
    let id = show(&h, cx).expect("the first notice shows");
    assert_eq!(notices(&h, cx).len(), 1);
    action(&h, cx, id, 0);
    assert!(notices(&h, cx).is_empty(), "the notice closed");
    assert_eq!(show(&h, cx), None);
    assert!(notices(&h, cx).is_empty());
}

#[gpui::test]
fn dont_show_again_is_remembered_in_the_storage_for_the_next_launch(cx: &mut TestAppContext) {
    let h = setup(cx);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("storage.json");
    cx.update(|cx| nv_shell::load_storage(cx, path.clone()));
    let id = show(&h, cx).expect("the notice shows");
    action(&h, cx, id, 0);
    cx.run_until_parked();
    let stored = cx.update(|cx| {
        nv_shell::folder::storage(cx).is_some_and(|s| s.is_never_show_again(NOTICE_ID))
    });
    assert!(stored, "kept under the notice's id");
    // A later launch reads it back from the file.
    let mut waited = 0;
    while !std::fs::read_to_string(&path).is_ok_and(|t| t.contains(NOTICE_ID)) {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(50));
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(20));
        waited += 1;
        assert!(waited < 200, "the storage was never written");
    }
    cx.update(|cx| nv_shell::load_storage(cx, path.clone()));
    assert_eq!(show(&h, cx), None);
}

#[gpui::test]
fn a_second_large_file_gets_its_own_notice(cx: &mut TestAppContext) {
    let h = setup(cx);
    let show_for = |cx: &mut TestAppContext, name: &'static str| {
        h.window
            .update(cx, |wb, _, cx| wb.show_large_file_notice(name, cx))
            .unwrap();
        cx.run_until_parked();
    };
    show_for(cx, "a.log");
    show_for(cx, "b.log");
    let texts: Vec<_> = notices(&h, cx).into_iter().map(|n| n.2).collect();
    assert_eq!(texts.len(), 2, "{texts:?}");
    assert!(texts[0].starts_with("a.log:") || texts[1].starts_with("a.log:"));
    // The same file again is the same notice.
    show_for(cx, "a.log");
    assert_eq!(notices(&h, cx).len(), 2);
}

#[gpui::test]
fn choosing_an_action_closes_the_notification(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, "{}\n");
    let id = show(&h, cx).unwrap();
    action(&h, cx, id, 1);
    assert!(
        notices(&h, cx).iter().all(|(n, _, _)| *n != id),
        "the warning is gone"
    );
}

#[gpui::test]
fn opening_a_big_file_shows_the_notice_once(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, "{}\n");
    let big = h.file("big.log", &"aaaa\n".repeat(300_001));
    h.open(cx, &big);
    let n = notices(&h, cx);
    assert_eq!(n.len(), 1, "{n:?}");
    assert_eq!(n[0].2, MESSAGE);
    // A small file adds nothing.
    let small = h.file("small.log", "aaaa\n");
    h.open(cx, &small);
    assert_eq!(notices(&h, cx).len(), 1);
}

#[gpui::test]
fn with_the_setting_off_a_big_file_opens_without_the_notice(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, r#"{ "editor.largeFileOptimizations": false }"#);
    let big = h.file("big.log", &"aaaa\n".repeat(300_001));
    h.open(cx, &big);
    assert!(notices(&h, cx).is_empty());
}

#[gpui::test]
fn a_virtual_document_follows_the_large_file_setting(cx: &mut TestAppContext) {
    let big = "line\n".repeat(300_001);
    let large = |h: &Harness, cx: &mut TestAppContext, name: &'static str| {
        let big = big.clone();
        h.window
            .update(cx, move |wb, window, cx| {
                let id = wb.open_virtual_document(name, big, "plaintext", window, cx);
                wb.doc(id)
                    .unwrap()
                    .primary_view()
                    .read(cx)
                    .editor()
                    .is_large_file()
            })
            .unwrap()
    };
    let h = setup(cx);
    assert!(large(&h, cx, "Virtual A"), "on by default");
    let h = setup(cx);
    user_settings(cx, &h, r#"{ "editor.largeFileOptimizations": false }"#);
    assert!(!large(&h, cx, "Virtual B"), "the setting is honoured");
}
