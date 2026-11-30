//! Attachments in the panel: the `#` / `@` mention picker, the pills, paste, and sending a
//! message with its attachments (pre-audit T15-06, T15-08, T15-09).
mod support;

use gpui::{App, ClipboardItem, Image, ImageFormat, TestAppContext, Window};
use nv_agent_panel::{
    Documents, MentionItem, TextPos,
    attach_ui::{ATTACH_TIP, NO_SELECTION, UNSUPPORTED_IMAGE},
};
use nv_chat::{
    attachment::{AddResult, Attachment},
    mention::{self, SpecialItem},
};
use nv_fake_agent::{Recorder, Script};
use nv_keymap::Value;
use nv_text::TextEdit;
use serde_json::json;
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};
use support::*;

/// Editors with a fixed file list, an optional selection and problems.
#[derive(Default)]
struct Docs {
    files: RefCell<Vec<PathBuf>>,
    selection: RefCell<Option<Attachment>>,
    active: RefCell<Option<PathBuf>>,
    problems: RefCell<Vec<String>>,
    asked: RefCell<Vec<String>>,
    /// A file open in an editor, with its unsaved text.
    open: RefCell<Option<(PathBuf, String)>>,
}

impl Documents for Docs {
    fn open_text(&self, _: &Path, _: &App) -> Option<String> {
        None
    }
    fn open_range(
        &self,
        path: &Path,
        start: TextPos,
        end: TextPos,
        max_bytes: usize,
        _: &App,
    ) -> Option<Option<String>> {
        let open = self.open.borrow();
        let (_, text) = open.as_ref().filter(|(p, _)| p == path)?;
        let rope = nv_text::Rope::from_str(text);
        let at = |t: TextPos| {
            rope.point_to_offset(nv_text::Point::new(t.line as usize, t.column as usize))
        };
        let range = at(start)..at(end);
        Some((range.len() <= max_bytes).then(|| rope.slice(range).into_owned()))
    }
    fn edit_open(&self, path: &Path, _: &[TextEdit], _: &mut App) -> Result<(), String> {
        Err(format!("{} is not open", path.display()))
    }
    fn reload(&self, _: &[PathBuf], _: &mut App) {}
    fn open(&self, _: &Path, _: Option<u32>, _: &mut Window, _: &mut App) {}
    fn workspace_files(&self, query: &str, limit: usize, _: &App) -> Vec<PathBuf> {
        self.asked.borrow_mut().push(query.to_string());
        let files = self.files.borrow();
        mention::rank(query, &files, limit)
            .into_iter()
            .map(|i| files[i].clone())
            .collect()
    }
    fn active_selection(&self, _: &App) -> Option<Attachment> {
        self.selection.borrow().clone()
    }
    fn active_file(&self, _: &App) -> Option<PathBuf> {
        self.active.borrow().clone()
    }
    fn problems(&self, path: Option<&Path>, _: &App) -> Vec<String> {
        let lines = self.problems.borrow().clone();
        match path {
            Some(p) => lines
                .into_iter()
                .map(|l| format!("{} {l}", p.display()))
                .collect(),
            None => lines,
        }
    }
}

struct T {
    h: Harness,
    docs: Rc<Docs>,
    rec: Recorder,
}

impl T {
    fn path(&self, rel: &str) -> PathBuf {
        self.h.dir.path().canonicalize().unwrap().join(rel)
    }
}

fn panel_with(cx: &mut TestAppContext, script: Script) -> T {
    let rec = Recorder::default();
    let script = Script {
        record: Some(rec.clone()),
        ..script
    };
    let docs = Rc::new(Docs::default());
    let h = setup_docs(
        cx,
        script,
        Some(agents()),
        None,
        |d| d.to_path_buf(),
        docs.clone(),
    );
    let t = T { h, docs, rec };
    for f in ["src/main.rs", "src/domain.rs", "README.md"] {
        let p = t.path(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, format!("// {f}\n")).unwrap();
        t.docs.files.borrow_mut().push(p);
    }
    t
}

fn panel(cx: &mut TestAppContext) -> T {
    panel_with(cx, steps(json!([{"do": "text", "text": "ok"}])))
}

fn items(t: &mut T) -> Vec<MentionItem> {
    t.h.cx.run_until_parked();
    t.h.read(|p, _| p.mention().map(|m| m.items.clone()).unwrap_or_default())
}

fn file_items(t: &T, rels: &[&str]) -> Vec<MentionItem> {
    rels.iter().map(|r| MentionItem::Path(t.path(r))).collect()
}

fn attachments(t: &mut T) -> Vec<Attachment> {
    t.h.read(|p, _| p.attachments().to_vec())
}

fn file(t: &T, rel: &str) -> Attachment {
    Attachment::File { path: t.path(rel) }
}

fn attach(t: &mut T, a: Attachment) -> AddResult {
    t.h.panel.update(&mut t.h.cx, |p, cx| p.attach(a, cx))
}

fn notices(t: &mut T) -> Vec<String> {
    t.h.read(|p, _| p.notices().iter().map(|n| n.text.clone()).collect())
}

#[gpui::test]
fn typing_hash_opens_the_picker(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    t.h.type_text("look at #ma");
    // The fake ranks absolute paths, so a subsequence can match the temp folder's name.
    assert_eq!(
        items(&mut t)[..2],
        file_items(&t, &["src/main.rs", "src/domain.rs"])
    );
    assert!(t.h.bounds("chat-mention-picker").is_some());
    assert!(t.h.bounds("chat-mention-item-1").is_some());
    assert_eq!(t.docs.asked.borrow().last().map(String::as_str), Some("ma"));
}

#[gpui::test]
fn at_offers_files_only(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    t.h.type_text("@");
    assert_eq!(
        items(&mut t),
        file_items(&t, &["src/main.rs", "src/domain.rs", "README.md"])
    );
}

#[gpui::test]
fn hash_with_empty_query_offers_selection_and_problems_first(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    t.h.type_text("#");
    let got = items(&mut t);
    assert_eq!(
        got[..2],
        [
            MentionItem::Special(SpecialItem::Selection),
            MentionItem::Special(SpecialItem::Problems)
        ]
    );
    assert_eq!(got.len(), 5);
}

#[gpui::test]
fn a_hash_inside_a_word_opens_nothing(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    t.h.type_text("issue#ma");
    assert!(items(&mut t).is_empty());
    assert!(t.h.bounds("chat-mention-picker").is_none());
}

#[gpui::test]
fn enter_accepts_and_removes_the_mention(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    t.h.type_text("look at #ma");
    items(&mut t);
    t.h.keys("enter");
    t.h.cx.run_until_parked();
    assert_eq!(t.h.input_text(), "look at ");
    assert_eq!(attachments(&mut t), [file(&t, "src/main.rs")]);
    assert!(t.h.read(|p, _| p.mention().is_none()));
    assert!(
        t.h.read(|p, _| p.thread().entries.is_empty()),
        "enter went to the picker, not to send"
    );
}

#[gpui::test]
fn down_then_tab_accepts_the_second_item(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    t.h.type_text("#ma");
    items(&mut t);
    t.h.keys("down");
    t.h.keys("tab");
    t.h.cx.run_until_parked();
    assert_eq!(t.h.input_text(), "");
    assert_eq!(attachments(&mut t), [file(&t, "src/domain.rs")]);
}

#[gpui::test]
fn up_wraps_to_the_last_item(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    t.h.type_text("@");
    items(&mut t);
    t.h.keys("up");
    t.h.keys("enter");
    t.h.cx.run_until_parked();
    assert_eq!(attachments(&mut t), [file(&t, "README.md")]);
}

#[gpui::test]
fn clicking_an_item_accepts_it(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    t.h.type_text("#ma");
    items(&mut t);
    t.h.click("chat-mention-item-1");
    assert_eq!(attachments(&mut t), [file(&t, "src/domain.rs")]);
}

#[gpui::test]
fn a_folder_is_attached_as_a_folder(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    let src = t.path("src");
    t.docs.files.borrow_mut().insert(0, src.clone());
    t.h.type_text("@sr");
    items(&mut t);
    t.h.keys("enter");
    t.h.cx.run_until_parked();
    assert_eq!(attachments(&mut t), [Attachment::Folder { path: src }]);
}

#[gpui::test]
fn escape_dismisses_and_keeps_the_text(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    t.h.type_text("#ma");
    items(&mut t);
    t.h.keys("escape");
    t.h.cx.run_until_parked();
    assert!(t.h.read(|p, _| p.mention().is_none()));
    assert_eq!(t.h.input_text(), "#ma");
    t.h.type_text("i");
    assert!(items(&mut t).is_empty(), "it stays closed for that mention");
    t.h.type_text(" #");
    assert!(!items(&mut t).is_empty(), "a new mention opens it again");
}

#[gpui::test]
fn moving_the_cursor_out_closes_the_picker(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    t.h.type_text("look #ma");
    items(&mut t);
    t.h.keys("left left");
    assert!(!items(&mut t).is_empty(), "still inside the mention");
    t.h.keys("home");
    assert!(items(&mut t).is_empty());
    assert!(t.h.bounds("chat-mention-picker").is_none());
}

#[gpui::test]
fn the_open_picker_has_the_keys_not_the_input(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    t.h.focus_input();
    let before = t.h.context();
    assert!(before.is_true("inChatInput"));
    t.h.type_text("#ma");
    items(&mut t);
    assert_eq!(t.h.context().get("inChatInput"), Some(&Value::Bool(false)));
}

#[gpui::test]
fn selection_item_attaches_the_active_selection(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    let sel = Attachment::lines(t.path("src/main.rs"), 2, 3);
    *t.docs.selection.borrow_mut() = Some(sel.clone());
    t.h.type_text("#sel");
    assert_eq!(
        items(&mut t)[0],
        MentionItem::Special(SpecialItem::Selection)
    );
    t.h.keys("enter");
    t.h.cx.run_until_parked();
    assert_eq!(attachments(&mut t), [sel]);
}

#[gpui::test]
fn selection_item_without_a_selection_says_so(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    t.h.type_text("#sel");
    items(&mut t);
    t.h.keys("enter");
    t.h.cx.run_until_parked();
    assert!(attachments(&mut t).is_empty());
    assert_eq!(notices(&mut t), [NO_SELECTION]);
}

#[gpui::test]
fn problems_item_attaches_problem_lines(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    *t.docs.problems.borrow_mut() = vec!["1:1 error: bad".into()];
    t.h.type_text("#prob");
    items(&mut t);
    t.h.keys("enter");
    t.h.cx.run_until_parked();
    assert_eq!(
        attachments(&mut t),
        [Attachment::Problems {
            path: None,
            lines: vec!["1:1 error: bad".into()]
        }]
    );
    let main = t.path("src/main.rs");
    *t.docs.active.borrow_mut() = Some(main.clone());
    t.h.type_text("#prob");
    items(&mut t);
    t.h.keys("enter");
    t.h.cx.run_until_parked();
    assert_eq!(
        attachments(&mut t)[1],
        Attachment::Problems {
            path: Some(main.clone()),
            lines: vec![format!("{} 1:1 error: bad", main.display())]
        }
    );
}

#[gpui::test]
fn pills_render_and_remove(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    assert!(
        t.h.bounds("chat-attachments").is_none(),
        "hidden when empty"
    );
    let a = file(&t, "src/main.rs");
    let b = file(&t, "README.md");
    attach(&mut t, a);
    attach(&mut t, b.clone());
    assert!(t.h.bounds("chat-attachments").is_some());
    assert!(t.h.bounds("chat-attachment-1").is_some());
    t.h.click("chat-attachment-remove-0");
    assert_eq!(attachments(&mut t), [b]);
    t.h.click("chat-attachment-remove-0");
    assert!(attachments(&mut t).is_empty());
    assert!(t.h.bounds("chat-attachments").is_none());
}

#[gpui::test]
fn backspace_in_an_empty_input_removes_the_last_pill(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    let a = file(&t, "src/main.rs");
    attach(&mut t, a.clone());
    let b = file(&t, "README.md");
    attach(&mut t, b);
    t.h.focus_input();
    t.h.type_text("x");
    t.h.keys("backspace");
    t.h.cx.run_until_parked();
    assert_eq!(attachments(&mut t).len(), 2, "the first one deleted the x");
    t.h.keys("backspace");
    t.h.cx.run_until_parked();
    assert_eq!(attachments(&mut t), [a]);
}

#[gpui::test]
fn duplicate_attach_is_ignored(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    let a = file(&t, "src/main.rs");
    assert_eq!(attach(&mut t, a.clone()), AddResult::Added);
    assert_eq!(attach(&mut t, a), AddResult::Duplicate);
    assert_eq!(attachments(&mut t).len(), 1);
    assert!(notices(&mut t).is_empty());
}

fn sent_blocks(t: &T, prompt: usize) -> Vec<nv_acp::schema::v1::ContentBlock> {
    t.rec.get().prompts[prompt].clone()
}

#[gpui::test]
fn submit_sends_attachments_and_clears_them(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    let a = file(&t, "src/main.rs");
    attach(&mut t, a);
    t.h.focus_input();
    t.h.type_text("look");
    t.h.keys("enter");
    t.h.until("the turn ends", |p, _| !p.is_busy() && !said(p).is_empty());
    let blocks = sent_blocks(&t, 0);
    assert!(
        matches!(&blocks[1], nv_acp::schema::v1::ContentBlock::Resource(_)),
        "{blocks:?}"
    );
    assert!(attachments(&mut t).is_empty());
    assert!(t.h.bounds("chat-attachments").is_none());
    assert_eq!(t.h.input_text(), "");
}

fn resource_text(block: &nv_acp::schema::v1::ContentBlock) -> String {
    match block {
        nv_acp::schema::v1::ContentBlock::Resource(r) => match &r.resource {
            nv_acp::schema::v1::EmbeddedResourceResource::TextResourceContents(t) => t.text.clone(),
            other => panic!("not text: {other:?}"),
        },
        other => panic!("not a resource: {other:?}"),
    }
}

#[gpui::test]
fn a_selection_sends_the_open_documents_text_of_its_exact_range(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    // On disk: `// src/main.rs`; in the editor, not saved: `// unsaved edit`.
    let main = t.path("src/main.rs");
    *t.docs.open.borrow_mut() = Some((main.clone(), "// unsaved edit\n".into()));
    let sel = Attachment::Selection {
        path: main,
        start_line: 1,
        end_line: 1,
        start: TextPos::new(0, 3),
        end: TextPos::new(0, 10),
    };
    let send = |t: &mut T, n: usize| {
        attach(t, sel.clone());
        t.h.focus_input();
        t.h.type_text("why");
        t.h.keys("enter");
        t.h.until("the turn ends", move |p, _| {
            !p.is_busy()
                && p.thread()
                    .entries
                    .iter()
                    .filter(|e| matches!(e, nv_threads::Entry::Agent { .. }))
                    .count()
                    == n
        });
    };
    // The first message waits for the agent to start; the second goes at once.
    send(&mut t, 1);
    assert_eq!(resource_text(&sent_blocks(&t, 0)[1]), "unsaved");
    send(&mut t, 2);
    assert_eq!(resource_text(&sent_blocks(&t, 1)[1]), "unsaved");
    // Closed: the same range of the file on disk.
    *t.docs.open.borrow_mut() = None;
    send(&mut t, 3);
    assert_eq!(resource_text(&sent_blocks(&t, 2)[1]), "src/mai");
}

#[gpui::test]
fn an_attachments_only_message_is_sent(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    let a = file(&t, "README.md");
    attach(&mut t, a);
    t.h.focus_input();
    assert!(t.h.context().is_true("chatInputHasSendableContent"));
    t.h.keys("enter");
    t.h.until("the turn ends", |p, _| !p.is_busy() && !said(p).is_empty());
    assert_eq!(sent_blocks(&t, 0).len(), 1);
}

#[gpui::test]
fn what_was_not_sent_is_a_warning_in_the_chat(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    attach(
        &mut t,
        Attachment::Image {
            name: "Pasted Image".into(),
            mime: "image/png".into(),
            data: vec![1, 2, 3],
        },
    );
    t.h.focus_input();
    t.h.type_text("look");
    t.h.keys("enter");
    t.h.until("the turn ends", |p, _| !p.is_busy() && !said(p).is_empty());
    let warnings: Vec<String> = t.h.read(|p, _| {
        p.thread()
            .entries
            .iter()
            .filter_map(|e| match e {
                nv_threads::Entry::Notice { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    });
    assert_eq!(
        warnings,
        ["Image not sent because Fake Agent does not support images: Pasted Image"]
    );
}

#[gpui::test]
fn refused_send_keeps_text_and_attachments(cx: &mut TestAppContext) {
    let rec = Recorder::default();
    let docs = Rc::new(Docs::default());
    let mut h = setup_docs(cx, steps(json!([])), None, None, |d| d.to_path_buf(), docs);
    let a = Attachment::File {
        path: h.dir.path().join("a.rs"),
    };
    h.panel.update(&mut h.cx, |p, cx| p.attach(a.clone(), cx));
    h.focus_input();
    h.type_text("look");
    h.keys("enter");
    h.cx.run_until_parked();
    assert_eq!(h.input_text(), "look");
    assert_eq!(h.read(|p, _| p.attachments().to_vec()), [a]);
    assert!(rec.get().prompts.is_empty());
}

#[gpui::test]
fn a_queued_message_keeps_its_attachments(cx: &mut TestAppContext) {
    let mut t = panel_with(
        cx,
        steps(json!([{"do": "sleep", "ms": 300}, {"do": "text", "text": "ok"}])),
    );
    t.h.focus_input();
    t.h.type_text("first");
    t.h.keys("enter");
    t.h.until("the turn runs", |p, _| p.is_busy());
    let a = file(&t, "src/main.rs");
    attach(&mut t, a);
    t.h.type_text("second");
    t.h.panel.update(&mut t.h.cx, |p, cx| p.queue_message(cx));
    assert!(
        attachments(&mut t).is_empty(),
        "they went with the queued message"
    );
    t.h.until("both turns end", |p, _| {
        !p.is_busy() && p.thread().entries.len() >= 4
    });
    let blocks = sent_blocks(&t, 1);
    assert_eq!(blocks.len(), 2, "{blocks:?}");
    assert!(matches!(
        &blocks[1],
        nv_acp::schema::v1::ContentBlock::Resource(_)
    ));
}

#[gpui::test]
fn a_queued_message_the_agent_never_took_comes_back_with_attachments(cx: &mut TestAppContext) {
    let mut t = panel_with(
        cx,
        steps(json!([{"do": "sleep", "ms": 300}, {"do": "crash", "code": 3}])),
    );
    t.h.focus_input();
    t.h.type_text("first");
    t.h.keys("enter");
    t.h.until("the turn runs", |p, _| p.is_busy());
    let a = file(&t, "src/main.rs");
    attach(&mut t, a.clone());
    t.h.type_text("second");
    t.h.panel.update(&mut t.h.cx, |p, cx| p.queue_message(cx));
    t.h.until("the agent is gone", |p, _| !p.is_busy());
    t.h.until("the message is back", |p, cx| {
        p.input().read(cx).text() == "second"
    });
    assert_eq!(attachments(&mut t), [a]);
}

fn paste(t: &mut T, format: ImageFormat, bytes: Vec<u8>) {
    t.h.focus_input();
    t.h.cx.write_to_clipboard(ClipboardItem::new_image(&Image {
        format,
        bytes,
        id: 7,
    }));
    t.h.keys("cmd-v");
    t.h.cx.run_until_parked();
}

#[gpui::test]
fn paste_image_adds_a_pasted_image_pill(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    paste(&mut t, ImageFormat::Png, vec![1, 2, 3]);
    paste(&mut t, ImageFormat::Jpeg, vec![4, 5, 6]);
    assert_eq!(
        attachments(&mut t),
        [
            Attachment::Image {
                name: "Pasted Image".into(),
                mime: "image/png".into(),
                data: vec![1, 2, 3]
            },
            Attachment::Image {
                name: "Pasted Image 2".into(),
                mime: "image/jpeg".into(),
                data: vec![4, 5, 6]
            }
        ]
    );
    assert_eq!(t.h.input_text(), "", "no text was pasted");
}

#[gpui::test]
fn unsupported_image_format_is_a_notice(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    paste(&mut t, ImageFormat::Tiff, vec![1, 2, 3]);
    assert!(attachments(&mut t).is_empty());
    assert_eq!(notices(&mut t), [UNSUPPORTED_IMAGE]);
}

#[gpui::test]
fn a_huge_pasted_image_is_refused_when_attached(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    paste(&mut t, ImageFormat::Png, vec![0; 6 << 20]);
    assert!(attachments(&mut t).is_empty());
    assert_eq!(
        notices(&mut t),
        ["The image Pasted Image is too large to be attached."]
    );
}

#[gpui::test]
fn welcome_shows_the_attach_tip(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    assert!(t.h.bounds("chat-welcome-tip").is_some());
    assert_eq!(
        ATTACH_TIP,
        "Reference files or folders with # to give the agent more context about the task."
    );
}

#[gpui::test]
fn context_key_chat_has_file_attachments(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    t.h.focus_input();
    assert_eq!(
        t.h.context().get("chatHasFileAttachments"),
        Some(&Value::Bool(false))
    );
    let src = t.path("src");
    attach(&mut t, Attachment::Folder { path: src });
    assert_eq!(
        t.h.context().get("chatHasFileAttachments"),
        Some(&Value::Bool(false)),
        "a folder is not a file"
    );
    let a = file(&t, "README.md");
    attach(&mut t, a);
    assert!(t.h.context().is_true("chatHasFileAttachments"));
}

#[gpui::test]
fn new_chat_clears_the_pills(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    let a = file(&t, "README.md");
    attach(&mut t, a);
    t.h.panel
        .update_in(&mut t.h.cx, |p, window, cx| p.new_chat(window, cx));
    assert!(attachments(&mut t).is_empty());
}

#[gpui::test]
fn remove_button_has_bundle_tooltip(cx: &mut TestAppContext) {
    use gpui::AppContext as _;
    struct DummyTip;
    impl gpui::Render for DummyTip {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div()
        }
    }

    let mut t = panel(cx);
    let tips: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let seen = tips.clone();
    t.h.panel.update(&mut t.h.cx, |p, _| {
        p.set_tooltip(Rc::new(move |text, cx| {
            seen.borrow_mut().push(text.to_string());
            cx.new(|_| DummyTip).into()
        }));
    });
    let a = file(&t, "README.md");
    attach(&mut t, a);
    let bounds =
        t.h.bounds("chat-attachment-remove-0")
            .expect("remove button bounds");
    t.h.cx
        .simulate_mouse_move(bounds.center(), None, gpui::Modifiers::default());
    t.h.cx
        .executor()
        .advance_clock(std::time::Duration::from_secs(2));
    t.h.cx.run_until_parked();
    t.h.cx.refresh().unwrap();
    assert_eq!(
        tips.borrow().as_slice(),
        ["Remove from context"],
        "expected bundle tooltip on attachment remove button"
    );
}

#[gpui::test]
fn two_queued_messages_are_one_with_the_attachments_of_both(cx: &mut TestAppContext) {
    let mut t = panel_with(
        cx,
        steps(json!([{"do": "sleep", "ms": 300}, {"do": "text", "text": "ok"}])),
    );
    t.h.focus_input();
    t.h.type_text("first");
    t.h.keys("enter");
    t.h.until("the turn runs", |p, _| p.is_busy());
    for (text, files) in [
        ("second", &["src/main.rs"][..]),
        ("third", &["src/main.rs", "README.md"][..]),
    ] {
        for f in files {
            let a = file(&t, f);
            attach(&mut t, a);
        }
        t.h.type_text(text);
        t.h.panel.update(&mut t.h.cx, |p, cx| p.queue_message(cx));
    }
    t.h.until("both turns end", |p, _| {
        !p.is_busy() && p.thread().entries.len() >= 4
    });
    let blocks = sent_blocks(&t, 1);
    match &blocks[0] {
        nv_acp::schema::v1::ContentBlock::Text(x) => assert_eq!(x.text, "second\n\nthird"),
        other => panic!("{other:?}"),
    }
    assert_eq!(blocks.len(), 3, "main.rs once, README.md once: {blocks:?}");
}
