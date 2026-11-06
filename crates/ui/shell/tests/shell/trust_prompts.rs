//! The Workspace Trust prompts: the dialog specs (the bundle's strings, buttons and order) and
//! the answers' effect on trust.
use crate::support;

use gpui::TestAppContext;
use nv_shell::dialog::{DialogIcon, DialogSpec};
use nv_shell::trust::{
    RequestButton, RequestButtonKind, TrustRequest, open_files_dialog_spec, request_dialog_spec,
    resource_dialog_spec, startup_dialog_spec, strings,
};
use nv_workspace::Storage;
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};
use support::{Harness, setup_with};

const DOCS: &str = "https://aka.ms/vscode-workspace-trust";

fn labels(spec: &DialogSpec) -> Vec<String> {
    spec.buttons.iter().map(|b| b.label.clone()).collect()
}

#[test]
fn the_startup_dialog_is_the_bundles() {
    let spec = startup_dialog_spec(Path::new("/home/u/proj"), "notvscode");
    assert_eq!(
        spec.message,
        "Do you trust the authors of the files in this folder?"
    );
    assert_eq!(
        spec.details,
        vec![
            "notvscode provides features that may automatically execute files in this folder."
                .to_string(),
            format!(
                "If you don't trust the authors of these files, we recommend to continue in restricted mode as the files may be malicious. See [our docs]({DOCS}) to learn more."
            ),
            "`/home/u/proj`".to_string(),
        ]
    );
    assert_eq!(
        labels(&spec),
        [
            "&&Yes, I trust the authors",
            "&&No, I don't trust the authors"
        ]
    );
    assert_eq!(
        spec.buttons[0].sublabel.as_deref(),
        Some("Trust folder and enable all features")
    );
    assert_eq!(
        spec.buttons[1].sublabel.as_deref(),
        Some("Open folder in restricted mode")
    );
    assert_eq!(
        spec.checkbox,
        Some((
            "Trust the authors of all files in the parent folder 'u'".to_string(),
            false
        ))
    );
    assert!(spec.disable_close);
    assert_eq!(spec.icon, Some(DialogIcon::Shield));
    assert!(spec.cancel.is_none());
    // A root has no parent to trust.
    assert!(
        startup_dialog_spec(Path::new("/"), "notvscode")
            .checkbox
            .is_none()
    );
}

#[test]
fn the_request_dialog_defaults_and_overrides() {
    let spec = request_dialog_spec(&TrustRequest::default());
    assert_eq!(
        spec.message,
        "Do you trust the authors of the files in this folder?"
    );
    assert_eq!(
        spec.details,
        vec![
            "A feature you are trying to use may be a security risk if you do not trust the source of the files or folders you currently have open.".to_string(),
            format!("If you don't trust the authors of these files, we do not recommend continuing as the files may be malicious. See [our docs]({DOCS}) to learn more."),
        ]
    );
    assert_eq!(labels(&spec), ["&&Trust Folder & Continue", "&&Manage"]);
    assert_eq!(
        spec.cancel.as_ref().map(|c| c.label.as_str()),
        Some("Cancel")
    );
    assert_eq!(spec.icon, Some(DialogIcon::Shield));

    // A custom message replaces only the first detail.
    let custom = request_dialog_spec(&TrustRequest {
        message: Some("Creating a terminal process requires executing code".into()),
        buttons: None,
    });
    assert_eq!(
        custom.details[0],
        "Creating a terminal process requires executing code"
    );
    assert_eq!(custom.details.len(), 2);
    assert_eq!(custom.details[1], spec.details[1]);

    // A caller-supplied Cancel is the cancel button, not a second one.
    let own = request_dialog_spec(&TrustRequest {
        message: None,
        buttons: Some(vec![
            RequestButton {
                label: "&&Trust".into(),
                kind: RequestButtonKind::ContinueWithTrust,
            },
            RequestButton {
                label: "Nope".into(),
                kind: RequestButtonKind::Cancel,
            },
        ]),
    });
    assert_eq!(labels(&own), ["&&Trust"]);
    assert_eq!(own.cancel.as_ref().map(|c| c.label.as_str()), Some("Nope"));
}

#[test]
fn the_resource_dialog_is_the_bundles() {
    let spec = resource_dialog_spec(Path::new("/a/b"), None);
    assert_eq!(
        spec.message,
        "Do you trust the authors of the files in this folder?"
    );
    assert_eq!(
        spec.details,
        vec![
            "You are trying to open an untrusted folder. Do you trust the authors of this content?"
                .to_string(),
            format!(
                "If you don't trust the authors of these files, we recommend not continuing as the files may be malicious. See [our docs]({DOCS}) to learn more."
            ),
            "`/a/b`".to_string(),
        ]
    );
    assert_eq!(labels(&spec), ["&&Trust Folder & Continue"]);
    assert!(spec.cancel.is_some());
    let custom = resource_dialog_spec(Path::new("/a/b"), Some("Agents need it"));
    assert_eq!(custom.details[0], "Agents need it");
}

#[test]
fn the_open_files_dialog_is_the_bundles() {
    let ws = open_files_dialog_spec(false);
    assert_eq!(
        ws.message,
        "Do you want to allow untrusted files in this workspace?"
    );
    assert_eq!(
        ws.details[0],
        "You are trying to open untrusted files in a workspace which is trusted."
    );
    assert_eq!(
        ws.details[1],
        format!(
            "If you don't want to open untrusted files, we recommend to open them in Restricted Mode in a new window as the files may be malicious. See [our docs]({DOCS}) to learn more."
        )
    );
    assert_eq!(
        ws.checkbox,
        Some(("Remember my decision for all workspaces".to_string(), false))
    );
    assert_eq!(labels(&ws), ["&&Open", "Open in &&Restricted Mode"]);
    let empty = open_files_dialog_spec(true);
    assert_eq!(
        empty.message,
        "Do you want to allow untrusted files in this window?"
    );
    assert_eq!(
        empty.details[0],
        "You are trying to open untrusted files in a window which is trusted."
    );
}

#[test]
fn the_strings_carry_their_nls_numbers() {
    assert_eq!(
        strings::TERMINAL_TRUST,
        "Creating a terminal process requires executing code"
    );
}

// Flows.

struct Dirs {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Dirs {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        Dirs { _dir: dir, root }
    }
    fn storage_path(&self) -> PathBuf {
        self.root.join("state").join("storage.json")
    }
}

/// An untrusted workbench on a folder `<root>/parent/ws`.
fn untrusted(cx: &mut TestAppContext, d: &Dirs) -> (Harness, PathBuf) {
    let ws = d.root.join("parent").join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    let storage = d.storage_path();
    let h = setup_with(cx, move |cx| nv_shell::load_storage(cx, storage));
    let folder = ws.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(folder, window, cx))
        .unwrap();
    cx.run_until_parked();
    (h, ws)
}

fn trusted(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window
        .update(cx, |wb, _, _| wb.is_workspace_trusted())
        .unwrap()
}

type Slot = Rc<RefCell<Option<bool>>>;

fn watch(cx: &mut TestAppContext, task: gpui::Task<bool>) -> Slot {
    let slot: Slot = Rc::default();
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach()
    });
    cx.run_until_parked();
    slot
}

fn request(h: &Harness, cx: &mut TestAppContext, req: TrustRequest) -> Slot {
    let task = h
        .window
        .update(cx, |wb, window, cx| {
            wb.request_workspace_trust(req, window, cx)
        })
        .unwrap();
    watch(cx, task)
}

fn dialog_open(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window.update(cx, |wb, _, _| wb.dialog_open()).unwrap()
}

fn press(h: &Harness, cx: &mut TestAppContext, keys: &str) {
    cx.simulate_keystrokes(h.any, keys);
    cx.run_until_parked();
}

#[gpui::test]
fn the_trust_button_trusts_the_folder_and_resolves_true(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let (h, ws) = untrusted(cx, &d);
    let slot = request(&h, cx, TrustRequest::default());
    assert!(dialog_open(&h, cx));
    assert_eq!(*slot.borrow(), None, "nothing resolves before the answer");
    press(&h, cx, "enter");
    assert_eq!(*slot.borrow(), Some(true));
    assert!(trusted(&h, cx));
    assert!(
        Storage::load(&d.storage_path())
            .workspace_trust
            .is_path_trusted(&ws)
    );
}

#[gpui::test]
fn manage_resolves_false_and_opens_the_trust_editor_command(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let (h, _) = untrusted(cx, &d);
    let slot = request(&h, cx, TrustRequest::default());
    press(&h, cx, "tab enter");
    assert_eq!(*slot.borrow(), Some(false));
    assert!(!trusted(&h, cx));
    let calls = h
        .window
        .update(cx, |wb, _, _| wb.trust_manage_calls())
        .unwrap();
    assert_eq!(calls, 1);
}

#[gpui::test]
fn cancel_resolves_false_and_changes_nothing(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let (h, _) = untrusted(cx, &d);
    let slot = request(&h, cx, TrustRequest::default());
    press(&h, cx, "escape");
    assert_eq!(*slot.borrow(), Some(false));
    assert!(!trusted(&h, cx));
    assert!(!dialog_open(&h, cx));
    assert!(
        !d.storage_path().exists()
            || Storage::load(&d.storage_path())
                .workspace_trust
                .trusted_paths()
                .is_empty()
    );
    let calls = h
        .window
        .update(cx, |wb, _, _| wb.trust_manage_calls())
        .unwrap();
    assert_eq!(calls, 0);
}

#[gpui::test]
fn a_request_when_trusted_resolves_without_a_dialog(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let (h, _) = untrusted(cx, &d);
    h.window
        .update(cx, |wb, window, cx| {
            wb.set_workspace_trust(true, window, cx)
        })
        .unwrap();
    let slot = request(&h, cx, TrustRequest::default());
    assert_eq!(*slot.borrow(), Some(true));
    assert!(!dialog_open(&h, cx));
}

#[gpui::test]
fn two_requests_share_one_dialog(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let (h, _) = untrusted(cx, &d);
    let a = request(&h, cx, TrustRequest::default());
    let b = request(&h, cx, TrustRequest::default());
    press(&h, cx, "enter");
    assert_eq!(*a.borrow(), Some(true));
    assert_eq!(*b.borrow(), Some(true));
    assert!(!dialog_open(&h, cx), "one dialog served both");
}

#[gpui::test]
fn the_resource_dialog_trusts_the_path(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let (h, _) = untrusted(cx, &d);
    let other = d.root.join("other");
    std::fs::create_dir_all(&other).unwrap();
    let path = other.clone();
    let task = h
        .window
        .update(cx, |wb, window, cx| {
            wb.request_resource_trust(path, None, window, cx)
        })
        .unwrap();
    let slot = watch(cx, task);
    assert!(dialog_open(&h, cx));
    press(&h, cx, "enter");
    assert_eq!(*slot.borrow(), Some(true));
    assert!(
        Storage::load(&d.storage_path())
            .workspace_trust
            .is_path_trusted(&other)
    );
    // The window's own folder stays untrusted.
    assert!(!trusted(&h, cx));

    // A trusted path needs no dialog; Escape on a fresh one resolves false.
    let path = other.clone();
    let task = h
        .window
        .update(cx, |wb, window, cx| {
            wb.request_resource_trust(path, None, window, cx)
        })
        .unwrap();
    assert_eq!(*watch(cx, task).borrow(), Some(true));
    let third = d.root.join("third");
    std::fs::create_dir_all(&third).unwrap();
    let task = h
        .window
        .update(cx, |wb, window, cx| {
            wb.request_resource_trust(third, None, window, cx)
        })
        .unwrap();
    let slot = watch(cx, task);
    press(&h, cx, "escape");
    assert_eq!(*slot.borrow(), Some(false));
}

#[gpui::test]
fn startup_yes_trusts_the_folder_and_no_leaves_it_restricted(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let (h, ws) = untrusted(cx, &d);
    h.window
        .update(cx, |wb, window, cx| {
            wb.show_startup_trust_dialog(window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(dialog_open(&h, cx));
    // Escape does nothing: only a button answers.
    press(&h, cx, "escape");
    assert!(dialog_open(&h, cx));
    press(&h, cx, "tab enter");
    assert!(!dialog_open(&h, cx));
    assert!(!trusted(&h, cx));
    assert!(
        Storage::load(&d.storage_path())
            .flags(&ws)
            .trust_prompt_shown
    );

    h.window
        .update(cx, |wb, window, cx| {
            wb.show_startup_trust_dialog(window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    press(&h, cx, "enter");
    assert!(trusted(&h, cx));
    assert!(
        Storage::load(&d.storage_path())
            .workspace_trust
            .is_path_trusted(&ws)
    );
}

#[gpui::test]
fn startup_yes_with_the_checkbox_trusts_the_parent_folder(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let (h, ws) = untrusted(cx, &d);
    h.window
        .update(cx, |wb, window, cx| {
            wb.show_startup_trust_dialog(window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    // The checkbox is first in tab order and holds the focus; Space checks it.
    press(&h, cx, "shift-tab space tab enter");
    assert!(trusted(&h, cx));
    let store = Storage::load(&d.storage_path()).workspace_trust;
    let parent = ws.parent().unwrap();
    assert!(store.trusted_paths().iter().any(|p| p == parent));
    assert!(
        !store.trusted_paths().iter().any(|p| p == &ws),
        "the folder rides on its parent"
    );
}

#[gpui::test]
fn a_dialog_answered_after_the_window_closes_does_not_panic(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let (h, _) = untrusted(cx, &d);
    let slot = request(&h, cx, TrustRequest::default());
    h.window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    // The waiter learns the request ended without trust.
    assert_eq!(*slot.borrow(), Some(false));
}

#[test]
fn a_folder_name_cannot_break_out_of_the_code_span() {
    let detail = |p: &str| resource_dialog_spec(Path::new(p), None).details[2].clone();
    assert_eq!(detail("/a/b"), "`/a/b`");
    // The fence is one longer than the longest run of backticks in the name.
    assert_eq!(
        detail("/a/x` [click](https://evil.example) `y"),
        "``/a/x` [click](https://evil.example) `y``"
    );
    assert_eq!(detail("/a/``b"), "```/a/``b```");
    // A name that starts or ends with a backtick is padded, as CommonMark asks.
    assert_eq!(detail("`/a"), "`` `/a ``");
    // A line break (legal in a macOS name) cannot start a new paragraph or block.
    assert_eq!(detail("/a/b\n\n# heading"), "`/a/b  # heading`");
    assert!(!startup_dialog_spec(Path::new("/a/b\nc"), "x").details[2].contains('\n'));
}

/// Presses `keys`, then lets the dialog's answer reach its waiting task inside an update of
/// the window (the answer lands in AppKit's sheet and animation run loops, while the app is
/// borrowed), then lets a frame pass.
fn press_while_busy(h: &Harness, cx: &mut TestAppContext, keys: &str) {
    for key in keys.split(' ') {
        // The answer is sent when this update's effects flush; nothing runs it yet.
        h.any
            .update(cx, |_, window, cx| {
                window.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(), cx);
            })
            .unwrap();
    }
    h.any
        .update(cx, |_, _, cx| cx.background_executor().run_until_parked())
        .unwrap();
    crate::busy_app::next_frame(cx);
}

/// B-3: a trust answer that lands while the app is busy still finishes the request, so the
/// waiters are answered and a later request gets a dialog of its own.
#[gpui::test]
fn a_workspace_trust_answer_that_finds_the_app_busy_still_finishes(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let (h, _) = untrusted(cx, &d);
    let slot = request(&h, cx, TrustRequest::default());
    assert!(dialog_open(&h, cx));
    press_while_busy(&h, cx, "escape");
    assert_eq!(*slot.borrow(), Some(false), "the waiter was answered");
    let again = request(&h, cx, TrustRequest::default());
    assert!(
        dialog_open(&h, cx),
        "a new dialog, not a queue behind the old one"
    );
    press(&h, cx, "enter");
    assert_eq!(*again.borrow(), Some(true));
}

#[gpui::test]
fn a_resource_trust_answer_that_finds_the_app_busy_still_finishes(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let (h, _) = untrusted(cx, &d);
    let other = d.root.join("other");
    std::fs::create_dir_all(&other).unwrap();
    let path = other.clone();
    let task = h
        .window
        .update(cx, |wb, window, cx| {
            wb.request_resource_trust(path, None, window, cx)
        })
        .unwrap();
    let slot = watch(cx, task);
    assert!(dialog_open(&h, cx));
    press_while_busy(&h, cx, "enter");
    assert_eq!(*slot.borrow(), Some(true));
    assert!(
        Storage::load(&d.storage_path())
            .workspace_trust
            .is_path_trusted(&other)
    );
}

#[gpui::test]
fn a_startup_trust_answer_that_finds_the_app_busy_still_finishes(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let (h, ws) = untrusted(cx, &d);
    h.window
        .update(cx, |wb, window, cx| {
            wb.show_startup_trust_dialog(window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    press_while_busy(&h, cx, "enter");
    assert!(trusted(&h, cx));
    assert!(
        Storage::load(&d.storage_path())
            .workspace_trust
            .is_path_trusted(&ws)
    );
}
