//! Change File Encoding: Reopen with Encoding and Save with Encoding, the encoding list, the
//! status entry and `files.encoding` per language.
use crate::support;

use gpui::TestAppContext;
use nv_fs::encoding::encode;
use support::{Harness, setup};

type Row = (String, Option<String>, Option<String>);

fn user_settings(h: &Harness, cx: &mut TestAppContext, text: &str) {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
}

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn rows(h: &Harness, cx: &mut TestAppContext) -> Vec<Row> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.quick
                .as_ref()
                .unwrap()
                .picker
                .read(cx)
                .items()
                .iter()
                .map(|i| (i.label.clone(), i.separator.clone(), i.description.clone()))
                .collect()
        })
        .unwrap()
}

fn labels(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    rows(h, cx).into_iter().map(|r| r.0).collect()
}

fn placeholder(h: &Harness, cx: &mut TestAppContext) -> String {
    h.window
        .update(cx, |wb, _, cx| {
            wb.quick
                .as_ref()
                .unwrap()
                .picker
                .read(cx)
                .placeholder(cx)
                .to_string()
        })
        .unwrap()
}

fn pick(h: &Harness, cx: &mut TestAppContext, query: &str) {
    cx.simulate_input(h.any, query);
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
}

fn write(h: &Harness, name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let path = h.dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

fn encoding_label(h: &Harness, cx: &mut TestAppContext) -> String {
    h.window
        .update(cx, |wb, _, cx| {
            wb.editor_status_entries(cx)
                .into_iter()
                .find(|e| e.id == "status.editor.encoding")
                .unwrap()
                .text
        })
        .unwrap()
}

fn doc_state(h: &Harness, cx: &mut TestAppContext) -> (&'static str, bool, bool) {
    h.window
        .update(cx, |wb, _, cx| {
            let d = wb.active_document().unwrap();
            (d.meta.encoding, d.meta.read_only, d.is_dirty(cx))
        })
        .unwrap()
}

const LATIN: &[u8] = b"caf\xE9 cr\xE8me\n";

// Enough Japanese for the detector to be sure.
const JA: &str = "吾輩は猫である。名前はまだ無い。どこで生れたかとんと見当がつかぬ。何でも薄暗いじめじめした所でニャーニャー泣いていた事だけは記憶している。吾輩はここで始めて人間というものを見た。\n";

#[gpui::test]
fn the_action_picker_depends_on_untitled_and_read_only(cx: &mut TestAppContext) {
    let h = setup(cx);
    // Nothing open.
    run(&h, cx, "workbench.action.editor.changeEncoding");
    assert_eq!(labels(&h, cx), vec!["No text editor active at this time"]);
    cx.simulate_keystrokes(h.any, "escape");

    // Untitled: Save with Encoding only (the second picker at once).
    cx.simulate_keystrokes(h.any, "cmd-n");
    run(&h, cx, "workbench.action.editor.changeEncoding");
    assert_eq!(placeholder(&h, cx), "Select File Encoding to Save with");
    assert!(labels(&h, cx).contains(&"UTF-8 with BOM".to_string()));
    cx.simulate_keystrokes(h.any, "escape");

    // A file: both actions.
    let plain = h.file("a.txt", "hello\n");
    h.open(cx, &plain);
    run(&h, cx, "workbench.action.editor.changeEncoding");
    assert_eq!(placeholder(&h, cx), "Select Action");
    assert_eq!(
        labels(&h, cx),
        vec!["Reopen with Encoding", "Save with Encoding"]
    );
    cx.simulate_keystrokes(h.any, "escape");

    // A read-only file (not valid UTF-8): Reopen with Encoding only.
    let latin = write(&h, "latin.txt", LATIN);
    h.open(cx, &latin);
    assert!(doc_state(&h, cx).1);
    run(&h, cx, "workbench.action.editor.changeEncoding");
    assert_eq!(placeholder(&h, cx), "Select File Encoding to Reopen File");
}

#[gpui::test]
fn reopen_lists_the_configured_encoding_first_then_by_order_and_hides_encode_only(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    user_settings(&h, cx, r#"{ "files.encoding": "shiftjis" }"#);
    let path = h.file("a.txt", "ascii only\n");
    h.open(cx, &path);
    assert_eq!(encoding_label(&h, cx), "Shift JIS");
    run(&h, cx, "workbench.action.editor.changeEncoding");
    pick(&h, cx, "Reopen");
    let r = rows(&h, cx);
    assert_eq!(r.len(), 48, "49 entries without the encode-only one");
    assert_eq!(
        r[0],
        (
            "Japanese (Shift JIS)".to_string(),
            None,
            Some("shiftjis".to_string())
        )
    );
    assert_eq!(r[1].0, "UTF-8");
    assert_eq!(r[1].2.as_deref(), Some("utf8"));
    assert_eq!(r[2].0, "UTF-16 LE");
    assert!(!r.iter().any(|r| r.0 == "UTF-8 with BOM"));
    assert_eq!(r.last().unwrap().0, "Western European DOS (CP 850)");
    cx.simulate_keystrokes(h.any, "escape");

    // Save with Encoding offers the encode-only entry.
    run(&h, cx, "workbench.action.editor.changeEncoding");
    pick(&h, cx, "Save with");
    assert_eq!(placeholder(&h, cx), "Select File Encoding to Save with");
    let r = rows(&h, cx);
    assert_eq!(r.len(), 49);
    assert_eq!(r[0].0, "Japanese (Shift JIS)");
    assert_eq!(r[2].0, "UTF-8 with BOM");
}

#[gpui::test]
fn a_guessed_encoding_is_prepended_with_the_guessed_description(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = write(&h, "ja.txt", &encode(JA, "shiftjis").unwrap());
    h.open(cx, &path);
    assert_eq!(doc_state(&h, cx), ("utf8", true, false));
    // Read-only: the encoding list opens at once.
    run(&h, cx, "workbench.action.editor.changeEncoding");
    let r = rows(&h, cx);
    assert_eq!(
        r[0],
        (
            "Japanese (Shift JIS)".to_string(),
            None,
            Some("Guessed from content".to_string())
        )
    );
    assert_eq!(r[1].0, "UTF-8");
    assert_eq!(r[1].1.as_deref(), Some(""), "a separator under the guess");
    assert_eq!(
        r.iter().filter(|r| r.0 == "Japanese (Shift JIS)").count(),
        1,
        "the guess leaves the list"
    );
}

#[gpui::test]
fn reopen_redecodes_the_file_and_the_status_label_changes(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = write(&h, "latin.txt", LATIN);
    h.open(cx, &path);
    assert!(h.text(cx).contains('\u{FFFD}'));
    assert_eq!(encoding_label(&h, cx), "UTF-8");
    run(&h, cx, "workbench.action.editor.changeEncoding");
    pick(&h, cx, "windows1252");
    assert_eq!(h.text(cx), "café crème\n");
    assert_eq!(encoding_label(&h, cx), "Windows 1252");
    assert_eq!(doc_state(&h, cx), ("windows1252", false, false));
    // The file is untouched.
    assert_eq!(std::fs::read(&path).unwrap(), LATIN);
}

#[gpui::test]
fn reopen_of_a_dirty_document_asks_and_discard_reopens(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = write(&h, "latin.txt", b"abc \xE9\n");
    // Opened as Windows 1252 so that the document is writable.
    user_settings(&h, cx, r#"{ "files.encoding": "windows1252" }"#);
    h.open(cx, &path);
    assert_eq!(doc_state(&h, cx), ("windows1252", false, false));
    cx.simulate_input(h.any, "typed ");
    assert!(doc_state(&h, cx).2);
    run(&h, cx, "workbench.action.editor.changeEncoding");
    pick(&h, cx, "Reopen");
    pick(&h, cx, "iso88591");
    let (message, detail) = cx.pending_prompt().unwrap();
    assert_eq!(
        message,
        "Do you want to revert the active text editor and reopen with a different encoding?"
    );
    assert_eq!(detail, "This will discard any unsaved changes.");
    // Cancel keeps the edits.
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(doc_state(&h, cx).2);
    assert!(h.text(cx).starts_with("typed "));

    run(&h, cx, "workbench.action.editor.changeEncoding");
    pick(&h, cx, "Reopen");
    pick(&h, cx, "iso88591");
    cx.simulate_prompt_answer("Discard Changes and Reopen");
    cx.run_until_parked();
    assert_eq!(h.text(cx), "abc é\n");
    assert_eq!(doc_state(&h, cx), ("iso88591", false, false));
}

#[gpui::test]
fn save_with_encoding_writes_the_bytes_in_that_encoding_and_keeps_it_for_later_saves(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let path = h.file("a.txt", "café\n");
    h.open(cx, &path);
    assert_eq!(doc_state(&h, cx), ("utf8", false, false));
    run(&h, cx, "workbench.action.editor.changeEncoding");
    pick(&h, cx, "Save with");
    pick(&h, cx, "windows1252");
    assert_eq!(std::fs::read(&path).unwrap(), b"caf\xE9\n");
    assert_eq!(doc_state(&h, cx), ("windows1252", false, false));
    assert_eq!(encoding_label(&h, cx), "Windows 1252");
    // A later ordinary save keeps the encoding.
    cx.simulate_input(h.any, "ü");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert_eq!(std::fs::read(&path).unwrap(), b"\xFCcaf\xE9\n");

    // UTF-16 and UTF-8 with BOM write their BOM.
    run(&h, cx, "workbench.action.editor.changeEncoding");
    pick(&h, cx, "Save with");
    pick(&h, cx, "utf8bom");
    assert_eq!(
        std::fs::read(&path).unwrap(),
        [&[0xEF, 0xBB, 0xBF][..], "ücafé\n".as_bytes()].concat()
    );
    assert_eq!(encoding_label(&h, cx), "UTF-8 with BOM");
}

#[gpui::test]
fn an_unmappable_character_on_save_with_encoding_shows_an_error_and_writes_nothing(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let path = h.file("a.txt", "日本語\n");
    h.open(cx, &path);
    run(&h, cx, "workbench.action.editor.changeEncoding");
    pick(&h, cx, "Save with");
    pick(&h, cx, "windows1252");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "日本語\n");
    let message = h.status_message(cx).expect("an error is shown");
    assert!(message.contains("cannot be encoded"), "{message}");
    // The refused save gives the document back as it was: its own encoding, clean, so no
    // later save fails the same way (the text is unchanged on disk).
    let (encoding, _, dirty) = doc_state(&h, cx);
    assert_eq!(encoding, "utf8");
    assert!(!dirty, "the refused save leaves the document as it was");
}

#[gpui::test]
fn files_encoding_in_a_language_block_applies_to_that_language(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(
        &h,
        cx,
        r#"{ "[plaintext]": { "files.encoding": "windows1252" } }"#,
    );
    let txt = write(&h, "a.txt", LATIN);
    let md = write(&h, "b.rs", LATIN);
    h.open(cx, &txt);
    assert_eq!(h.text(cx), "café crème\n");
    assert_eq!(encoding_label(&h, cx), "Windows 1252");
    h.open(cx, &md);
    assert!(
        h.text(cx).contains('\u{FFFD}'),
        "Rust keeps files.encoding utf8"
    );
    assert_eq!(encoding_label(&h, cx), "UTF-8");
}

#[gpui::test]
fn auto_guess_off_means_the_configured_encoding_even_for_obvious_shift_jis(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let bytes = encode(JA, "shiftjis").unwrap();
    let off = write(&h, "off.txt", &bytes);
    h.open(cx, &off);
    assert_eq!(doc_state(&h, cx).0, "utf8");
    assert!(h.text(cx).contains('\u{FFFD}'));

    user_settings(&h, cx, r#"{ "files.autoGuessEncoding": true }"#);
    let on = write(&h, "on.txt", &bytes);
    h.open(cx, &on);
    assert_eq!(doc_state(&h, cx), ("shiftjis", false, false));
    assert_eq!(h.text(cx), JA);
    assert_eq!(encoding_label(&h, cx), "Shift JIS");
}

#[gpui::test]
fn a_new_untitled_document_and_new_file_follow_files_encoding(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(&h, cx, r#"{ "files.encoding": "utf8bom" }"#);
    cx.simulate_keystrokes(h.any, "cmd-n");
    assert_eq!(doc_state(&h, cx).0, "utf8bom");
    assert_eq!(encoding_label(&h, cx), "UTF-8 with BOM");
}
