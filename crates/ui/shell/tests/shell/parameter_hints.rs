//! Parameter hints over the fake server: `(` and `,` ask for signature help once typing
//! pauses, the active parameter follows the commas, a closed call hides them; shift+cmd+space
//! asks at once; Up and Down go through overloads; Escape closes.
use crate::support;

use gpui::TestAppContext;
use nv_lsp::lsp::{ParameterInformation, ParameterLabel, SignatureInformation};
use nv_shell::parameter_hints::parameter_range;
use std::time::Duration;
use support::Harness;
use support::fake::{ready, setup, until};

fn typed(h: &Harness, cx: &mut TestAppContext, text: &str) {
    for c in text.chars() {
        cx.simulate_input(h.any, &c.to_string());
        cx.run_until_parked();
    }
}

fn keys(h: &Harness, cx: &mut TestAppContext, keys: &str) {
    cx.simulate_keystrokes(h.any, keys);
    cx.run_until_parked();
}

/// The signature shown, active parameter in brackets, with the overload counter.
fn hints(h: &Harness, cx: &mut TestAppContext) -> Option<(String, String, Vec<String>)> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.parameter_hints_widget().map(|w| {
                let w = w.read(cx);
                (w.signature(), w.overloads(), w.docs())
            })
        })
        .unwrap()
}

/// Let the 120ms delay pass, then wait for `want`.
fn settle(h: &Harness, cx: &mut TestAppContext, want: Option<&str>) {
    cx.executor().advance_clock(Duration::from_millis(120));
    until(cx, "the parameter hints", |cx| {
        hints(h, cx).map(|(s, _, _)| s).as_deref() == want
    });
}

fn end_of_text(h: &Harness, cx: &mut TestAppContext) {
    keys(h, cx, "cmd-down");
}

#[gpui::test]
fn typing_a_call_shows_the_signature_and_follows_the_commas(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn add() {}\n");
    h.open(cx, &p);
    ready(&h, cx);
    end_of_text(&h, cx);
    typed(&h, cx, "add(");
    cx.executor().advance_clock(Duration::from_millis(119));
    cx.run_until_parked();
    assert_eq!(hints(&h, cx), None, "not before the delay");
    settle(&h, cx, Some("add([a: i32], b: i32) -> i32"));
    let (_, overloads, docs) = hints(&h, cx).unwrap();
    assert_eq!(overloads, "1/1");
    assert_eq!(docs, vec!["the first".to_string(), "Calls add".to_string()]);
    assert!(h.context_true(cx, "parameterHintsVisible"));
    assert!(!h.context_true(cx, "parameterHintsMultipleSignatures"));
    typed(&h, cx, "1,");
    settle(&h, cx, Some("add(a: i32, [b: i32]) -> i32"));
    // `)` is no trigger character, but the edit asks again: the call is closed.
    typed(&h, cx, "2)");
    settle(&h, cx, None);
    assert!(!h.context_true(cx, "parameterHintsVisible"));
}

#[gpui::test]
fn shift_cmd_space_asks_at_once_and_escape_closes(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn add() {}\nadd(1, \n");
    h.open(cx, &p);
    ready(&h, cx);
    end_of_text(&h, cx);
    keys(&h, cx, "up end");
    keys(&h, cx, "shift-cmd-space");
    until(cx, "the parameter hints", |cx| hints(&h, cx).is_some());
    assert_eq!(hints(&h, cx).unwrap().0, "add(a: i32, [b: i32]) -> i32");
    keys(&h, cx, "escape");
    assert_eq!(hints(&h, cx), None);
    // Moving the cursor does not bring them back.
    keys(&h, cx, "left");
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    assert_eq!(hints(&h, cx), None);
}

#[gpui::test]
fn up_and_down_go_through_the_overloads_and_wrap(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn over() {}\n");
    h.open(cx, &p);
    ready(&h, cx);
    end_of_text(&h, cx);
    typed(&h, cx, "over(");
    settle(&h, cx, Some("over([a: i32]) -> i32"));
    assert!(h.context_true(cx, "parameterHintsMultipleSignatures"));
    assert_eq!(hints(&h, cx).unwrap().1, "1/2");
    keys(&h, cx, "down");
    assert_eq!(hints(&h, cx).unwrap().0, "over([a: i32], b: i32) -> i32");
    assert_eq!(hints(&h, cx).unwrap().1, "2/2");
    keys(&h, cx, "down");
    assert_eq!(
        hints(&h, cx).unwrap().1,
        "1/2",
        "editor.parameterHints.cycle"
    );
    keys(&h, cx, "up");
    assert_eq!(hints(&h, cx).unwrap().1, "2/2");
    assert_eq!(h.text(cx), "fn over() {}\nover()", "the keys only chose");
}

#[gpui::test]
fn parameter_hints_enabled_off_stops_typing_from_asking(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn add() {}\n");
    h.open(cx, &p);
    ready(&h, cx);
    h.window
        .update(cx, |wb, _, _| {
            wb.settings
                .set_user(Some(r#"{ "editor.parameterHints.enabled": false }"#))
                .unwrap()
        })
        .unwrap();
    end_of_text(&h, cx);
    typed(&h, cx, "add(");
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    assert_eq!(hints(&h, cx), None);
    keys(&h, cx, "shift-cmd-space");
    until(cx, "the parameter hints", |cx| hints(&h, cx).is_some());
}

#[test]
fn a_parameter_is_found_by_its_offsets_or_its_name_standing_alone() {
    let sig = |label: &str, params: Vec<ParameterLabel>| SignatureInformation {
        label: label.into(),
        documentation: None,
        parameters: Some(
            params
                .into_iter()
                .map(|label| ParameterInformation {
                    label,
                    documentation: None,
                })
                .collect(),
        ),
        active_parameter: None,
    };
    let s = sig(
        "f(ab, b, é: u8)",
        vec![
            ParameterLabel::Simple("b".into()),
            ParameterLabel::LabelOffsets([9, 14]),
            ParameterLabel::LabelOffsets([9, 99]),
            ParameterLabel::Simple(String::new()),
        ],
    );
    assert_eq!(parameter_range(&s, 0), Some(6..7), "not the b of ab");
    assert_eq!(parameter_range(&s, 1), Some(9..15), "UTF-16 offsets");
    assert_eq!(parameter_range(&s, 2), None);
    assert_eq!(parameter_range(&s, 3), None);
    assert_eq!(parameter_range(&s, 4), None);
}

/// The same for the signature hints of a document forgotten while they show.
#[gpui::test]
fn closing_the_document_ends_its_hints(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn add() {}\nadd(1, \n");
    h.open(cx, &p);
    ready(&h, cx);
    end_of_text(&h, cx);
    keys(&h, cx, "up end");
    keys(&h, cx, "shift-cmd-space");
    until(cx, "the parameter hints", |cx| hints(&h, cx).is_some());
    h.window
        .update(cx, |wb, _, _| {
            let id = wb.active_document().unwrap().id;
            wb.forget_document(id);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(hints(&h, cx), None);
    assert!(!h.context_true(cx, "parameterHintsVisible"));
}
