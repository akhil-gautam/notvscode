//! The modal dialog (VS Code's custom dialog: `.monaco-dialog-box`): keyboard, queueing,
//! blocking of the workbench behind it and its metrics.
use crate::support;

use gpui::TestAppContext;
use nv_shell::dialog::{self, DialogAnswer, DialogButton, DialogIcon, DialogSpec, strip_mnemonic};
use std::{cell::RefCell, rc::Rc};
use support::{Harness, setup};

fn button(id: u32, label: &str) -> DialogButton {
    DialogButton {
        label: label.to_string(),
        sublabel: None,
        id,
    }
}

fn spec(buttons: Vec<DialogButton>) -> DialogSpec {
    DialogSpec {
        message: "Message".into(),
        details: vec!["Detail with `code` and [a link](https://example.com).".into()],
        icon: Some(DialogIcon::Shield),
        buttons,
        cancel: None,
        checkbox: None,
        disable_close: false,
    }
}

type Slot = Rc<RefCell<Option<DialogAnswer>>>;

/// Show `spec`; the slot fills when the dialog is answered.
fn show(h: &Harness, cx: &mut TestAppContext, spec: DialogSpec) -> Slot {
    let slot: Slot = Rc::default();
    let task = h
        .window
        .update(cx, |wb, window, cx| wb.show_dialog(spec, window, cx))
        .unwrap();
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

fn open(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window.update(cx, |wb, _, _| wb.dialog_open()).unwrap()
}

#[test]
fn strip_mnemonic_removes_double_ampersands_and_keeps_single_ones() {
    assert_eq!(
        strip_mnemonic("&&Yes, I trust the authors"),
        "Yes, I trust the authors"
    );
    assert_eq!(
        strip_mnemonic("&&Trust Folder & Continue"),
        "Trust Folder & Continue"
    );
    assert_eq!(
        strip_mnemonic("Open in &&Restricted Mode"),
        "Open in Restricted Mode"
    );
    assert_eq!(strip_mnemonic("plain"), "plain");
    assert_eq!(strip_mnemonic("a && b &&"), "a  b ");
}

#[gpui::test]
fn enter_answers_the_first_button_and_tab_moves_between_buttons(cx: &mut TestAppContext) {
    let h = setup(cx);
    let slot = show(&h, cx, spec(vec![button(10, "A"), button(20, "B")]));
    assert!(open(&h, cx));
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(
        *slot.borrow(),
        Some(DialogAnswer {
            button: Some(10),
            checkbox: false
        })
    );
    assert!(!open(&h, cx));

    let slot = show(&h, cx, spec(vec![button(10, "A"), button(20, "B")]));
    cx.simulate_keystrokes(h.any, "tab enter");
    cx.run_until_parked();
    assert_eq!(slot.borrow().as_ref().and_then(|a| a.button), Some(20));

    // Tab wraps, shift-tab goes back.
    let slot = show(&h, cx, spec(vec![button(10, "A"), button(20, "B")]));
    cx.simulate_keystrokes(h.any, "tab tab enter");
    cx.run_until_parked();
    assert_eq!(slot.borrow().as_ref().and_then(|a| a.button), Some(10));
    let slot = show(&h, cx, spec(vec![button(10, "A"), button(20, "B")]));
    cx.simulate_keystrokes(h.any, "shift-tab enter");
    cx.run_until_parked();
    assert_eq!(slot.borrow().as_ref().and_then(|a| a.button), Some(20));
}

#[gpui::test]
fn escape_answers_cancel_unless_close_is_disabled(cx: &mut TestAppContext) {
    let h = setup(cx);
    let mut with_cancel = spec(vec![button(1, "OK")]);
    with_cancel.cancel = Some(button(9, "Cancel"));
    let slot = show(&h, cx, with_cancel);
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert_eq!(slot.borrow().as_ref().and_then(|a| a.button), Some(9));

    // No cancel button: Escape dismisses.
    let slot = show(&h, cx, spec(vec![button(1, "OK")]));
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert_eq!(
        *slot.borrow(),
        Some(DialogAnswer {
            button: None,
            checkbox: false
        })
    );

    let mut locked = spec(vec![button(1, "OK")]);
    locked.cancel = Some(button(9, "Cancel"));
    locked.disable_close = true;
    let slot = show(&h, cx, locked);
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert!(open(&h, cx), "Escape does nothing when close is disabled");
    assert!(slot.borrow().is_none());
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(slot.borrow().as_ref().and_then(|a| a.button), Some(1));
}

#[gpui::test]
fn the_checkbox_state_comes_back_with_the_button(cx: &mut TestAppContext) {
    let h = setup(cx);
    let mut s = spec(vec![button(1, "OK"), button(2, "No")]);
    s.checkbox = Some(("Remember".into(), false));
    let slot = show(&h, cx, s.clone());
    // The checkbox is before the buttons in the tab order; focus starts on the first button.
    cx.simulate_keystrokes(h.any, "shift-tab space tab enter");
    cx.run_until_parked();
    assert_eq!(
        *slot.borrow(),
        Some(DialogAnswer {
            button: Some(1),
            checkbox: true
        })
    );

    // Space twice: back to unchecked.
    let slot = show(&h, cx, s.clone());
    cx.simulate_keystrokes(h.any, "shift-tab space space tab enter");
    cx.run_until_parked();
    assert_eq!(slot.borrow().as_ref().map(|a| a.checkbox), Some(false));

    // A checkbox that starts checked.
    s.checkbox = Some(("Remember".into(), true));
    let slot = show(&h, cx, s);
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(slot.borrow().as_ref().map(|a| a.checkbox), Some(true));
}

#[gpui::test]
fn a_second_dialog_queues_behind_the_first(cx: &mut TestAppContext) {
    let h = setup(cx);
    let first = show(&h, cx, spec(vec![button(1, "First")]));
    let second = show(&h, cx, spec(vec![button(2, "Second")]));
    assert!(first.borrow().is_none() && second.borrow().is_none());
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(first.borrow().as_ref().and_then(|a| a.button), Some(1));
    assert!(second.borrow().is_none());
    assert!(
        open(&h, cx),
        "the second dialog shows once the first is answered"
    );
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(second.borrow().as_ref().and_then(|a| a.button), Some(2));
    assert!(!open(&h, cx));
}

#[gpui::test]
fn clicking_a_button_and_the_checkbox_answers(cx: &mut TestAppContext) {
    let h = setup(cx);
    let mut s = spec(vec![button(1, "OK"), button(2, "No")]);
    s.checkbox = Some(("Remember".into(), false));
    let slot = show(&h, cx, s);
    h.click(cx, "dialog-checkbox");
    h.click(cx, "dialog-button-1");
    cx.run_until_parked();
    assert_eq!(
        *slot.borrow(),
        Some(DialogAnswer {
            button: Some(2),
            checkbox: true
        })
    );
}

#[gpui::test]
fn input_behind_the_dialog_is_blocked(cx: &mut TestAppContext) {
    let h = setup(cx);
    let file = h.file("a.txt", "hello\n");
    h.open(cx, &file);
    let before = h.text(cx);
    let slot = show(&h, cx, spec(vec![button(1, "OK")]));
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    cx.run_until_parked();
    assert_eq!(h.text(cx), before, "typing reaches no editor");
    assert!(
        h.window.update(cx, |wb, _, _| wb.quick.is_none()).unwrap(),
        "no palette opens"
    );
    // A click on the status bar's Problems item would toggle the panel.
    h.click(cx, "status-problems");
    assert!(!h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
    assert!(slot.borrow().is_none());
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert!(slot.borrow().is_some());
}

#[gpui::test]
fn a_dialog_dropped_with_its_window_does_not_panic(cx: &mut TestAppContext) {
    let h = setup(cx);
    let slot = show(&h, cx, spec(vec![button(1, "OK")]));
    h.window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    // The question is moot: the waiter gets "dismissed".
    assert_eq!(
        *slot.borrow(),
        Some(DialogAnswer {
            button: None,
            checkbox: false
        })
    );
}

#[test]
fn the_dialog_metrics_are_the_bundles() {
    assert_eq!(dialog::MIN_WIDTH, 480.0);
    assert_eq!(dialog::MIN_WIDTH_VERTICAL, 350.0);
    assert_eq!(dialog::MAX_WIDTH_VW, 0.9);
    assert_eq!(dialog::MAX_HEIGHT_VH, 0.9);
    assert_eq!(dialog::MIN_HEIGHT, 75.0);
    assert_eq!(dialog::PADDING, 8.0);
    assert_eq!(dialog::ICON_SIZE, 24.0);
    assert_eq!(dialog::MESSAGE_FONT_SIZE, 14.0);
    assert_eq!(dialog::MESSAGE_MIN_HEIGHT, 22.0);
    assert_eq!(dialog::MESSAGE_MARGIN_BOTTOM, 4.0);
    assert_eq!(dialog::DETAIL_LINE_HEIGHT, 20.0);
    assert_eq!(dialog::BUTTONS_PAD_TOP, 20.0);
    assert_eq!(dialog::BUTTONS_MARGIN_LEFT, 67.0);
    assert_eq!(dialog::BUTTON_MARGIN, 4.0);
    assert_eq!(dialog::CHECKBOX_PAD_TOP, 15.0);
    assert_eq!(dialog::ROW_PADDING, (0.0, 8.0, 0.0, 12.0));
    assert_eq!(dialog::DIM, 0x00000080);
    assert_eq!(
        dialog::COLOR_KEYS,
        [
            "editorWidget.background",
            "editorWidget.foreground",
            "widget.shadow",
            "widget.border",
            "textLink.foreground",
        ]
    );
}

#[gpui::test]
fn the_dialog_is_drawn_over_the_window(cx: &mut TestAppContext) {
    let h = setup(cx);
    let _slot = show(&h, cx, spec(vec![button(1, "OK")]));
    let bounds = h.bounds(cx, "dialog-box").expect("the box is drawn");
    assert!(f32::from(bounds.size.width) >= dialog::MIN_WIDTH);
    assert!(f32::from(bounds.size.height) >= dialog::MIN_HEIGHT);
    let block = h.bounds(cx, "dialog-block").expect("the block is drawn");
    let window = h
        .window
        .update(cx, |_, window, _| window.viewport_size())
        .unwrap();
    assert_eq!(block.size, window, "the block covers the window");
}

#[gpui::test]
fn cancel_has_a_button_of_its_own(cx: &mut TestAppContext) {
    let h = setup(cx);
    let mut s = spec(vec![button(1, "OK")]);
    s.cancel = Some(button(2, "Cancel"));
    let slot = show(&h, cx, s.clone());
    h.click(cx, "dialog-button-1");
    cx.run_until_parked();
    assert_eq!(slot.borrow().as_ref().and_then(|a| a.button), Some(2));
    // Listed by the caller, it is not there twice.
    s.buttons.push(button(2, "Cancel"));
    show(&h, cx, s);
    assert!(h.bounds(cx, "dialog-button-1").is_some());
    assert!(h.bounds(cx, "dialog-button-2").is_none());
}
