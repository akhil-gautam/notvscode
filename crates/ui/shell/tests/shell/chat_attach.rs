//! Attaching context to the chat from the workbench: the attach commands, and Explorer and
//! Finder drops on the chat (pre-audit T15-01..03).
use crate::support;

use gpui::TestAppContext;
use nv_agent_panel::{Attachment, MentionItem, SpecialItem, TextPos};
use serde_json::json;
use std::fs;

fn dispatch(h: &support::Harness, cx: &mut TestAppContext, id: &str, args: serde_json::Value) {
    h.window
        .update(cx, |_, window, cx| {
            nv_shell::globals::dispatch_command(id, &nv_command::Args(args), window, cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn attachments(h: &support::Harness, cx: &mut TestAppContext) -> Vec<Attachment> {
    h.panel(cx).read_with(cx, |p, _| p.attachments().to_vec())
}

#[gpui::test]
fn commands_are_registered_with_the_bundle_titles(_: &mut TestAppContext) {
    let mut reg = nv_command::Registry::new();
    nv_shell::chat_attach::register_attach_commands(&mut reg);
    for (id, title) in [
        ("workbench.action.chat.attachFile", "Add File to Chat"),
        ("workbench.action.chat.attachFolder", "Add Folder to Chat"),
        (
            "workbench.action.chat.attachSelection",
            "Add Selection to Chat",
        ),
        ("workbench.action.chat.attachContext", "Add Context..."),
    ] {
        let entry = reg.get(id).expect(id);
        assert_eq!(entry.meta.title, title);
        assert_eq!(entry.meta.category, Some("Chat"));
    }
}

#[gpui::test]
fn attach_file_command_uses_the_path_argument(cx: &mut TestAppContext) {
    let h = support::setup_chat(cx, |_| support::steps(json!([])));
    let a = h.file("a.rs", "fn a() {}\n");
    dispatch(
        &h,
        cx,
        "workbench.action.chat.attachFile",
        json!({ "path": a }),
    );
    assert_eq!(attachments(&h, cx), [Attachment::File { path: a }]);
    assert!(
        h.window.update(cx, |wb, _, _| wb.aux_visible).unwrap(),
        "the chat opened"
    );
    assert!(h.context_true(cx, "inChatInput"));
}

#[gpui::test]
fn attach_file_command_defaults_to_the_active_file(cx: &mut TestAppContext) {
    let h = support::setup_chat(cx, |_| support::steps(json!([])));
    let a = h.file("a.rs", "fn a() {}\n");
    h.open(cx, &a);
    dispatch(&h, cx, "workbench.action.chat.attachFile", json!({}));
    assert_eq!(attachments(&h, cx), [Attachment::File { path: a }]);
    assert!(
        h.context_true(cx, "chatHasFileAttachments"),
        "a file is attached"
    );
}

#[gpui::test]
fn attach_folder_command_defaults_to_the_active_files_folder(cx: &mut TestAppContext) {
    let h = support::setup_chat(cx, |_| support::steps(json!([])));
    fs::create_dir(h.dir.join("src")).unwrap();
    let a = h.file("src/a.rs", "fn a() {}\n");
    h.open(cx, &a);
    dispatch(&h, cx, "workbench.action.chat.attachFolder", json!({}));
    assert_eq!(
        attachments(&h, cx),
        [Attachment::Folder {
            path: h.dir.join("src")
        }]
    );
    assert!(!h.context_true(cx, "chatHasFileAttachments"));
}

#[gpui::test]
fn attach_selection_command_attaches_the_selection_range(cx: &mut TestAppContext) {
    let h = support::setup_chat(cx, |_| support::steps(json!([])));
    let a = h.file("a.txt", "a\nb\nc\nd\n");
    h.open(cx, &a);
    cx.simulate_keystrokes(h.any, "down shift-down shift-down");
    dispatch(&h, cx, "workbench.action.chat.attachSelection", json!({}));
    assert_eq!(
        attachments(&h, cx),
        [Attachment::Selection {
            path: a,
            start_line: 2,
            end_line: 3,
            start: TextPos::new(1, 0),
            end: TextPos::new(3, 0),
        }]
    );
}

#[gpui::test]
fn attach_selection_with_an_empty_selection_takes_the_cursor_line(cx: &mut TestAppContext) {
    let h = support::setup_chat(cx, |_| support::steps(json!([])));
    let a = h.file("a.txt", "a\nbee\nc\n");
    h.open(cx, &a);
    cx.simulate_keystrokes(h.any, "down right");
    dispatch(&h, cx, "workbench.action.chat.attachSelection", json!({}));
    assert_eq!(
        attachments(&h, cx),
        [Attachment::Selection {
            path: a,
            start_line: 2,
            end_line: 2,
            start: TextPos::new(1, 0),
            end: TextPos::new(1, 3),
        }]
    );
}

#[gpui::test]
fn a_selection_sends_the_editors_unsaved_text_of_exactly_the_selected_part(
    cx: &mut TestAppContext,
) {
    let rec = nv_fake_agent::Recorder::default();
    let record = rec.clone();
    let h = support::setup_chat(cx, move |_| nv_fake_agent::Script {
        record: Some(record),
        ..support::steps(json!([{"do": "text", "text": "ok"}]))
    });
    let a = h.file("a.txt", "a\nbee\nc\n");
    h.open(cx, &a);
    // Line 2 becomes `Xbee`, not saved; then `Xbe` is selected, part of the line.
    cx.simulate_keystrokes(h.any, "down");
    cx.simulate_input(h.any, "X");
    cx.simulate_keystrokes(h.any, "left shift-right shift-right shift-right");
    dispatch(&h, cx, "workbench.action.chat.attachSelection", json!({}));
    assert_eq!(
        fs::read_to_string(&a).unwrap(),
        "a\nbee\nc\n",
        "it was saved"
    );
    cx.simulate_input(h.any, "why");
    cx.simulate_keystrokes(h.any, "enter");
    let sent = rec.clone();
    h.until(cx, "the message is sent", move |_, _| {
        !sent.get().prompts.is_empty()
    });
    let blocks = serde_json::to_value(&rec.get().prompts[0]).unwrap();
    let texts: Vec<&str> = blocks
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["type"] == "resource")
        .filter_map(|b| b["resource"]["text"].as_str())
        .collect();
    assert_eq!(texts, ["Xbe"], "{blocks}");
}

#[gpui::test]
fn the_selection_item_takes_only_a_real_selection(cx: &mut TestAppContext) {
    let h = support::setup_chat(cx, |_| support::steps(json!([])));
    let a = h.file("a.txt", "a\nbee\nc\n");
    h.open(cx, &a);
    let wb = h
        .window
        .update(cx, |_, _, cx| cx.entity().downgrade())
        .unwrap();
    let docs = nv_shell::chat::WorkbenchDocuments(wb);
    use nv_agent_panel::Documents;
    assert_eq!(cx.update(|cx| docs.active_selection(cx)), None);
    assert_eq!(cx.update(|cx| docs.active_file(cx)), Some(a.clone()));
    cx.simulate_keystrokes(h.any, "shift-down");
    assert_eq!(
        cx.update(|cx| docs.active_selection(cx)),
        Some(Attachment::Selection {
            path: a,
            start_line: 1,
            end_line: 1,
            start: TextPos::new(0, 0),
            end: TextPos::new(1, 0),
        })
    );
}

#[gpui::test]
fn attach_context_command_types_a_hash(cx: &mut TestAppContext) {
    let h = support::setup_chat(cx, |_| support::steps(json!([])));
    dispatch(&h, cx, "workbench.action.chat.attachContext", json!({}));
    let panel = h.panel(cx);
    let (text, first) = panel.read_with(cx, |p, cx| {
        (
            p.input().read(cx).text().to_string(),
            p.mention().map(|m| m.items[0].clone()),
        )
    });
    assert_eq!(text, "#");
    assert_eq!(first, Some(MentionItem::Special(SpecialItem::Selection)));
    // After a word it starts a new one.
    cx.simulate_keystrokes(h.any, "escape");
    cx.simulate_input(h.any, "look");
    dispatch(&h, cx, "workbench.action.chat.attachContext", json!({}));
    assert_eq!(
        panel.read_with(cx, |p, cx| p.input().read(cx).text().to_string()),
        "#look #"
    );
}

#[gpui::test]
fn the_picker_lists_the_folders_files(cx: &mut TestAppContext) {
    let h = support::setup_chat(cx, |_| support::steps(json!([])));
    let folder = h.dir.join("project");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("main.rs"), "fn main() {}\n").unwrap();
    fs::write(folder.join("lib.rs"), "\n").unwrap();
    let open = folder.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(open, window, cx))
        .unwrap();
    let wb = h
        .window
        .update(cx, |_, _, cx| cx.entity().downgrade())
        .unwrap();
    let docs = nv_shell::chat::WorkbenchDocuments(wb);
    use nv_agent_panel::Documents;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let found = loop {
        cx.run_until_parked();
        let found = cx.update(|cx| docs.workspace_files("main", 8, cx));
        if !found.is_empty() {
            break found;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for the file index"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    assert_eq!(found[0], folder.join("main.rs"));
}

#[gpui::test]
fn attach_paths_takes_files_and_folders(cx: &mut TestAppContext) {
    // What a Finder drop on the chat calls. The test platform's `FileDropEvent` did not
    // reach the aux bar's drop target (see the chunk report); the Explorer drag below goes
    // through the same target.
    let h = support::setup_chat(cx, |_| support::steps(json!([])));
    let a = h.file("a.rs", "\n");
    let docs = h.dir.join("docs");
    fs::create_dir(&docs).unwrap();
    let paths = vec![a.clone(), docs.clone()];
    cx.update(|cx| nv_shell::chat_attach::attach_paths(cx, paths));
    cx.run_until_parked();
    assert_eq!(
        attachments(&h, cx),
        [
            Attachment::File { path: a },
            Attachment::Folder { path: docs }
        ]
    );
    assert_eq!(h.tabs(cx), 0, "nothing opened");
    assert!(h.window.update(cx, |wb, _, _| wb.aux_visible).unwrap());
}

#[gpui::test]
fn explorer_drop_on_chat_attaches_file_and_folder(cx: &mut TestAppContext) {
    let h = support::setup_chat(cx, |_| support::steps(json!([])));
    let folder = h.dir.join("project");
    fs::create_dir_all(folder.join("docs")).unwrap();
    fs::write(folder.join("a.rs"), "\n").unwrap();
    let open = folder.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(open, window, cx))
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "ctrl-cmd-i");
    for row in ["explorer-row-0", "explorer-row-1"] {
        h.bounds(cx, "explorer");
        let from = h.bounds(cx, row).expect(row);
        let to = h.bounds(cx, "chat-input").expect("the chat input");
        let vcx = &mut gpui::VisualTestContext::from_window(h.any, cx);
        let none = gpui::Modifiers::none();
        vcx.simulate_mouse_down(from.center(), gpui::MouseButton::Left, none);
        vcx.simulate_mouse_move(to.center(), Some(gpui::MouseButton::Left), none);
        vcx.simulate_mouse_move(to.center(), Some(gpui::MouseButton::Left), none);
        vcx.simulate_mouse_up(to.center(), gpui::MouseButton::Left, none);
        cx.run_until_parked();
    }
    assert_eq!(
        attachments(&h, cx),
        [
            Attachment::Folder {
                path: folder.join("docs")
            },
            Attachment::File {
                path: folder.join("a.rs")
            }
        ]
    );
}

#[gpui::test]
fn deleting_a_file_drops_its_selection_and_file_pills(cx: &mut TestAppContext) {
    let h = support::setup_chat(cx, |_| support::steps(json!([])));
    let a = h.file("a.txt", "one\ntwo\nthree\n");
    let b = h.file("b.txt", "stay\n");
    let sub = h.dir.join("sub");
    fs::create_dir(&sub).unwrap();
    let c = h.file("sub/c.txt", "alpha\nbeta\n");

    // Open `a.txt`, make it dirty, and attach both a selection pill and a file pill.
    h.open(cx, &a);
    cx.simulate_keystrokes(h.any, "down");
    cx.simulate_input(h.any, "X");
    cx.simulate_keystrokes(h.any, "left shift-right");
    dispatch(&h, cx, "workbench.action.chat.attachSelection", json!({}));
    dispatch(
        &h,
        cx,
        "workbench.action.chat.attachFile",
        json!({ "path": a }),
    );
    dispatch(
        &h,
        cx,
        "workbench.action.chat.attachFile",
        json!({ "path": b }),
    );
    h.open(cx, &c);
    cx.simulate_keystrokes(h.any, "shift-down");
    dispatch(&h, cx, "workbench.action.chat.attachSelection", json!({}));
    assert_eq!(attachments(&h, cx).len(), 4);

    // Delete `a.txt` on disk (even while its buffer is open and dirty): both pills drop.
    fs::remove_file(&a).unwrap();
    let changed = vec![a.clone()];
    h.window
        .update(cx, |wb, window, cx| {
            wb.on_disk_changes(&changed, false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(
        !attachments(&h, cx)
            .iter()
            .any(|att| matches!(att, Attachment::Selection { path, .. } | Attachment::File { path } if path == &a)),
        "deleting a.txt must drop its selection and file pills: {:?}",
        attachments(&h, cx)
    );
    assert_eq!(attachments(&h, cx).len(), 2, "b.txt and sub/c.txt remain");

    // Delete ancestor folder `sub/`: selection pill for `sub/c.txt` drops.
    fs::remove_dir_all(&sub).unwrap();
    let changed = vec![sub.clone()];
    h.window
        .update(cx, |wb, window, cx| {
            wb.on_disk_changes(&changed, false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        attachments(&h, cx),
        [Attachment::File { path: b.clone() }],
        "deleting ancestor folder must drop selection pill inside it"
    );

    // Delete `b.txt` and trigger a rescan: remaining file pill drops and context key updates.
    fs::remove_file(&b).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.on_disk_changes(&[], true, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(
        attachments(&h, cx).is_empty(),
        "rescan must drop deleted b.txt"
    );
    assert!(!h.context_true(cx, "chatHasFileAttachments"));
}

#[gpui::test]
fn rescan_keeps_a_never_saved_documents_pill_and_still_drops_a_deleted_files(
    cx: &mut TestAppContext,
) {
    let h = support::setup_chat(cx, |_| support::steps(json!([])));
    let gone = h.file("gone.txt", "saved\n");
    let never = h.dir.join("never_saved.txt");
    h.open(cx, &gone);
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_paths(vec![never.clone()], true, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_input(h.any, "draft\n");
    dispatch(
        &h,
        cx,
        "workbench.action.chat.attachFile",
        json!({ "path": never }),
    );
    dispatch(
        &h,
        cx,
        "workbench.action.chat.attachFile",
        json!({ "path": gone }),
    );
    assert_eq!(attachments(&h, cx).len(), 2);
    assert!(
        h.window
            .update(cx, |wb, _, cx| {
                wb.documents.iter().any(|d| {
                    d.path.as_ref() == Some(&never) && (d.new_file || d.has_unsaved_edits(cx))
                })
            })
            .unwrap(),
        "precondition: never_saved.txt is open and unsaved"
    );

    fs::remove_file(&gone).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.on_disk_changes(&[], true, window, cx)
        })
        .unwrap();
    cx.run_until_parked();

    assert_eq!(
        attachments(&h, cx),
        [Attachment::File { path: never }],
        "a rescan must keep the unsaved document's pill and drop the deleted file's pill"
    );
}

#[gpui::test]
fn watching_each_attached_file_drops_out_of_folder_and_folderless_pills_and_keeps_live_ones_on_rescan(
    cx: &mut TestAppContext,
) {
    use std::time::{Duration, Instant};

    let h = support::setup_chat(cx, |_| support::steps(json!([])));
    let outside = tempfile::tempdir().unwrap();
    let outside_del = outside.path().join("outside_del.txt");
    let outside_keep = outside.path().join("outside_keep.txt");
    let outside2 = tempfile::tempdir().unwrap();
    fs::write(&outside_del, "bye\n").unwrap();
    fs::write(&outside_keep, "stay\n").unwrap();

    dispatch(
        &h,
        cx,
        "workbench.action.chat.attachFile",
        json!({ "path": outside_del }),
    );
    dispatch(
        &h,
        cx,
        "workbench.action.chat.attachFile",
        json!({ "path": outside_keep }),
    );
    assert_eq!(attachments(&h, cx).len(), 2);

    // A rescan must not drop pills for paths that still exist.
    h.window
        .update(cx, |wb, window, cx| {
            wb.on_disk_changes(&[], true, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        attachments(&h, cx).len(),
        2,
        "rescan must keep pills whose paths still exist"
    );

    // Deleting a file outside the workspace folder must drop its pill via its own
    // non-recursive watcher (no manual `on_disk_changes` call).
    fs::remove_file(&outside_del).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while attachments(&h, cx)
        .iter()
        .any(|att| matches!(att, Attachment::File { path } if path == &outside_del))
    {
        assert!(
            Instant::now() < deadline,
            "out-of-folder attached file pill was not dropped after deletion: {:?}",
            attachments(&h, cx)
        );
        std::thread::sleep(Duration::from_millis(25));
        cx.run_until_parked();
    }
    assert_eq!(
        attachments(&h, cx),
        [Attachment::File {
            path: outside_keep.clone()
        }],
        "only the deleted out-of-folder file pill should drop"
    );
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.attachment_watcher_count_for_test())
            .unwrap(),
        1,
        "dropped pill's watcher was released"
    );

    // Folderless window: close the folder, attach another file, delete it on disk, and
    // confirm the per-attachment watcher drops its pill without any workspace watcher.
    h.window
        .update(cx, |wb, window, cx| wb.close_folder(window, cx))
        .unwrap();
    cx.run_until_parked();
    let solo = outside2.path().join("folderless.txt");
    fs::write(&solo, "solo\n").unwrap();
    dispatch(
        &h,
        cx,
        "workbench.action.chat.attachFile",
        json!({ "path": solo }),
    );
    assert!(
        attachments(&h, cx)
            .iter()
            .any(|att| matches!(att, Attachment::File { path } if path == &solo))
    );
    fs::remove_file(&solo).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while attachments(&h, cx)
        .iter()
        .any(|att| matches!(att, Attachment::File { path } if path == &solo))
    {
        assert!(
            Instant::now() < deadline,
            "folderless attached file pill was not dropped after deletion: {:?}",
            attachments(&h, cx)
        );
        std::thread::sleep(Duration::from_millis(25));
        cx.run_until_parked();
    }
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.attachment_watcher_count_for_test())
            .unwrap(),
        1,
        "folderless drop released only its watcher; outside_keep's remains"
    );
    h.panel(cx).update(cx, |p, cx| p.remove_attachment(0, cx));
    cx.run_until_parked();
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.attachment_watcher_count_for_test())
            .unwrap(),
        0,
        "removing the final pill released the last watcher"
    );
}

#[gpui::test]
fn attachment_watchers_are_released_when_pills_are_removed_or_sent(cx: &mut TestAppContext) {
    let h = support::setup_chat(cx, |_| {
        support::steps(json!([{"do": "text", "text": "ok"}]))
    });
    let outside = tempfile::tempdir().unwrap();
    let f = outside.path().join("a.txt");
    fs::write(&f, "hello\n").unwrap();
    let count = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.attachment_watcher_count_for_test())
            .unwrap()
    };

    dispatch(
        &h,
        cx,
        "workbench.action.chat.attachFile",
        json!({ "path": f }),
    );
    assert_eq!(attachments(&h, cx).len(), 1);
    assert_eq!(count(cx), 1, "one attachment watch for one pill");

    h.panel(cx).update(cx, |p, cx| p.remove_attachment(0, cx));
    cx.run_until_parked();
    assert!(attachments(&h, cx).is_empty());
    assert_eq!(
        count(cx),
        0,
        "removing the last pill did not release its watch"
    );

    dispatch(
        &h,
        cx,
        "workbench.action.chat.attachFile",
        json!({ "path": f }),
    );
    assert_eq!(count(cx), 1, "re-attaching re-creates the watch");
    h.panel(cx).update(cx, |p, cx| {
        p.input()
            .update(cx, |i, cx| i.set_text("send with pill", cx));
        p.submit(cx);
    });
    cx.run_until_parked();
    assert!(
        attachments(&h, cx).is_empty(),
        "submit did not take the pills"
    );
    assert_eq!(
        count(cx),
        0,
        "submit without an immediate ContextChanged left the watcher behind"
    );
}
