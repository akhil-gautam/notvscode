//! Code actions over the fake server: cmd+. lists the server's actions for the selection
//! under group headers, Enter or a click applies one (resolving a lazy edit first), Escape
//! closes the list; nothing to offer says so at the cursor; Source Action... runs a
//! server command; the light bulb shows where the cursor rests on actions, the autofix one
//! over a preferred quick fix, and opens the list when clicked.
use crate::support;

use gpui::TestAppContext;
use nv_editor_view::Placement;
use nv_icons::Icon;
use std::time::Duration;
use support::Harness;
use support::fake::{counts, ready, setup, until};

const LIGHTBULB: &str = "LightBulbWidget";

fn keys(h: &Harness, cx: &mut TestAppContext, keys: &str) {
    cx.simulate_keystrokes(h.any, keys);
    cx.run_until_parked();
}

fn cursor_at(h: &Harness, cx: &mut TestAppContext, offset: usize) {
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(
                        offset,
                    )))
                })
            });
        })
        .unwrap();
    cx.run_until_parked();
}

fn rows(h: &Harness, cx: &mut TestAppContext) -> Option<Vec<String>> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.code_action_widget().map(|w| w.read(cx).rows())
        })
        .unwrap()
}

fn focused(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.code_action_widget()
                .and_then(|w| w.read(cx).focused().map(str::to_string))
        })
        .unwrap()
}

fn message(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view()
                .unwrap()
                .read(cx)
                .message()
                .map(str::to_string)
        })
        .unwrap()
}

fn bulb(h: &Harness, cx: &mut TestAppContext) -> Option<(Icon, usize, Placement)> {
    h.window
        .update(cx, |wb, _, cx| {
            let icon = wb.lightbulb_widget()?.read(cx).icon();
            let view = wb.active_view()?;
            let w = view.read(cx).content_widget(LIGHTBULB)?.clone();
            Some((icon, w.offset, w.placement))
        })
        .unwrap()
}

/// Open `text` and wait for its server and its problems.
fn open(h: &Harness, cx: &mut TestAppContext, text: &str, problems: usize) {
    let p = h.file("a.rs", text);
    h.open(cx, &p);
    ready(h, cx);
    until(cx, "diagnostics", |cx| counts(h, cx).total() == problems);
}

fn open_list(h: &Harness, cx: &mut TestAppContext) {
    keys(h, cx, "cmd-.");
    until(cx, "the action list", |cx| rows(h, cx).is_some());
}

/// Let the cursor rest past the automatic trigger's delay.
fn rest(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_millis(250));
    cx.run_until_parked();
}

#[gpui::test]
fn cmd_dot_lists_the_fixes_by_group_and_enter_applies_one(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    open(&h, cx, "let error = 1;\n", 1);
    cursor_at(&h, cx, 6);
    open_list(&h, cx);
    // The source action is left out, and the fix for the problem comes first.
    assert_eq!(
        rows(&h, cx).unwrap(),
        [
            "# Quick Fix",
            "Replace 'error' with 'fixed'",
            "# Rewrite",
            "Uppercase 'error'"
        ]
    );
    assert_eq!(
        focused(&h, cx).as_deref(),
        Some("Replace 'error' with 'fixed'")
    );
    assert!(h.context_true(cx, "codeActionMenuVisible"));
    let icons = h
        .window
        .update(cx, |wb, _, cx| {
            wb.code_action_widget().unwrap().read(cx).icons()
        })
        .unwrap();
    // The rewrite's wrench is `symbol-property`'s glyph.
    assert_eq!(icons, [Icon::LightBulb, Icon::SymbolProperty]);
    keys(&h, cx, "enter");
    assert_eq!(rows(&h, cx), None);
    until(cx, "the fix", |cx| h.text(cx) == "let fixed = 1;\n");
    keys(&h, cx, "cmd-z");
    assert_eq!(h.text(cx), "let error = 1;\n");
}

#[gpui::test]
fn up_and_down_wrap_over_the_actions_and_escape_closes(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    open(&h, cx, "let error = 1;\n", 1);
    cursor_at(&h, cx, 6);
    open_list(&h, cx);
    keys(&h, cx, "down");
    assert_eq!(focused(&h, cx).as_deref(), Some("Uppercase 'error'"));
    keys(&h, cx, "down");
    assert_eq!(
        focused(&h, cx).as_deref(),
        Some("Replace 'error' with 'fixed'")
    );
    keys(&h, cx, "up");
    assert_eq!(focused(&h, cx).as_deref(), Some("Uppercase 'error'"));
    keys(&h, cx, "escape");
    assert_eq!(rows(&h, cx), None);
    assert!(!h.context_true(cx, "codeActionMenuVisible"));
    // The keys move the cursor again.
    keys(&h, cx, "down");
    assert_eq!(h.text(cx), "let error = 1;\n");
    // A click on a row applies it.
    cursor_at(&h, cx, 6);
    open_list(&h, cx);
    h.click(cx, "action-row-3");
    until(cx, "the rewrite", |cx| h.text(cx) == "let ERROR = 1;\n");
}

#[gpui::test]
fn nothing_to_offer_says_so_at_the_cursor(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    open(&h, cx, "let x = 1;\n\n", 0);
    cursor_at(&h, cx, 11);
    keys(&h, cx, "cmd-.");
    until(cx, "the message", |cx| message(&h, cx).is_some());
    assert_eq!(message(&h, cx).unwrap(), "No code actions available");
    assert_eq!(rows(&h, cx), None);
    keys(&h, cx, "ctrl-shift-r");
    until(cx, "the message", |cx| {
        message(&h, cx).as_deref() == Some("No refactorings available")
    });
}

#[gpui::test]
fn a_lazy_edit_is_resolved_and_source_actions_run_their_command(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    open(&h, cx, "let lazy = 1;\n", 0);
    cursor_at(&h, cx, 5);
    open_list(&h, cx);
    assert_eq!(
        rows(&h, cx).unwrap(),
        [
            "# Extract",
            "Extract 'lazy'",
            "# Rewrite",
            "Uppercase 'lazy'"
        ]
    );
    keys(&h, cx, "enter");
    until(cx, "the resolved edit", |cx| {
        h.text(cx) == "let extracted = 1;\n"
    });
    h.window
        .update(cx, |_, window, cx| {
            nv_shell::dispatch_command(
                "editor.action.sourceAction",
                &nv_command::Args::none(),
                window,
                cx,
            )
        })
        .unwrap();
    until(cx, "the source actions", |cx| rows(&h, cx).is_some());
    assert_eq!(
        rows(&h, cx).unwrap(),
        ["# Source Action", "Run Fake Command"]
    );
    keys(&h, cx, "enter");
    until(cx, "the command's edit", |cx| {
        h.text(cx) == "// applied\nlet extracted = 1;\n"
    });
    // Only the lazy edit was resolved: a bare command has nothing to resolve.
    let resolved: Vec<String> = support::fake::server_log(&h, cx)
        .into_iter()
        .filter(|l| l.starts_with("codeAction/resolve"))
        .collect();
    assert_eq!(resolved, ["codeAction/resolve \"Extract 'lazy'\""]);
}

#[gpui::test]
fn an_action_whose_edit_fails_says_so(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    open(&h, cx, "let broken = 1;\n", 0);
    cursor_at(&h, cx, 5);
    open_list(&h, cx);
    assert_eq!(focused(&h, cx).as_deref(), Some("Fix 'broken'"));
    keys(&h, cx, "enter");
    until(cx, "the message", |cx| {
        h.window
            .update(cx, |wb, _, _| wb.status_message())
            .unwrap()
            .is_some()
    });
    assert_eq!(h.text(cx), "let broken = 1;\n", "nothing changed");
}

/// A document that closes takes its open list, light bulb and other sessions with it.
#[gpui::test]
fn closing_a_document_closes_its_action_list(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    open(&h, cx, "let ok  = 2;\n", 0);
    open_list(&h, cx);
    let id = h
        .window
        .update(cx, |wb, _, _| wb.active_document().unwrap().id)
        .unwrap();
    keys(&h, cx, "cmd-w");
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.doc(id).is_none())
            .unwrap()
    );
    assert_eq!(rows(&h, cx), None);
}

/// A multi-line edit from an action lands with the document's line endings, not the
/// server's `\n`.
#[gpui::test]
fn a_code_action_edit_on_a_crlf_file_keeps_crlf(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    open(&h, cx, "let lazy = 1;\r\nlet two = 2;\r\n", 0);
    cursor_at(&h, cx, 5);
    h.window
        .update(cx, |_, window, cx| {
            nv_shell::dispatch_command(
                "editor.action.sourceAction",
                &nv_command::Args::none(),
                window,
                cx,
            )
        })
        .unwrap();
    until(cx, "the source actions", |cx| rows(&h, cx).is_some());
    keys(&h, cx, "enter");
    // The command inserts a comment line of `\n`s at the top.
    until(cx, "the command's edit", |cx| {
        h.text(cx).starts_with("// applied")
    });
    assert_eq!(
        h.text(cx),
        "// applied\r\nlet lazy = 1;\r\nlet two = 2;\r\n"
    );
}

#[gpui::test]
fn the_light_bulb_shows_where_the_cursor_rests_on_actions(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    open(&h, cx, "let error = 1;\n\nlet ok  = 2;\nx\n", 1);
    // A preferred fix: the autofix bulb, on the free line below.
    cursor_at(&h, cx, 6);
    rest(cx);
    until(cx, "the light bulb", |cx| bulb(&h, cx).is_some());
    assert_eq!(
        bulb(&h, cx).unwrap(),
        (Icon::LightbulbAutofix, 15, Placement::Exact { dx: 0.0 })
    );
    // Only a refactoring: the plain bulb, on the free line above.
    cursor_at(&h, cx, 21);
    rest(cx);
    until(cx, "the plain bulb", |cx| {
        bulb(&h, cx).is_some_and(|b| b.0 == Icon::LightBulb)
    });
    assert_eq!(bulb(&h, cx).unwrap().1, 15);
    // Between two spaces (`editor.lightbulb.enabled: onCode`): none.
    cursor_at(&h, cx, 23);
    rest(cx);
    until(cx, "no bulb", |cx| bulb(&h, cx).is_none());
    // A click on the bulb opens its actions.
    cursor_at(&h, cx, 6);
    rest(cx);
    until(cx, "the light bulb", |cx| bulb(&h, cx).is_some());
    h.click(cx, "lightbulb");
    assert_eq!(
        rows(&h, cx).unwrap(),
        [
            "# Quick Fix",
            "Replace 'error' with 'fixed'",
            "# Rewrite",
            "Uppercase 'error'"
        ]
    );
}

#[gpui::test]
fn a_crowded_line_puts_the_bulb_in_the_gutter(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    open(&h, cx, "aaa\nlet error = 1;\nbbb\n", 1);
    cursor_at(&h, cx, 10);
    rest(cx);
    until(cx, "the light bulb", |cx| bulb(&h, cx).is_some());
    assert_eq!(
        bulb(&h, cx).unwrap(),
        (Icon::LightbulbAutofix, 4, Placement::Gutter)
    );
    // An edit takes it away until the cursor rests again.
    cx.simulate_input(h.any, "z");
    cx.run_until_parked();
    assert_eq!(bulb(&h, cx), None);
}

/// The list is cut to the room beside the line, so with more rows than fit, the keys
/// scroll the focused row into view (`List.reveal`).
#[gpui::test]
fn the_focused_row_scrolls_into_view(cx: &mut TestAppContext) {
    let h = setup(cx, &["--extra-actions", "60"]);
    open(&h, cx, "let error = 1;\n", 1);
    cursor_at(&h, cx, 6);
    open_list(&h, cx);
    let widget = h.bounds(cx, "action-widget").unwrap();
    // 60 rows of 24px do not fit in the window.
    assert!(widget.size.height < gpui::px(60.0 * 24.0), "{widget:?}");
    // Up from the first row wraps to the last.
    keys(&h, cx, "up");
    assert_eq!(focused(&h, cx).as_deref(), Some("Uppercase 'error'"));
    let widget = h.bounds(cx, "action-widget").unwrap();
    let last = h.bounds(cx, "action-row-63").unwrap();
    assert!(
        last.bottom() <= widget.bottom() && last.top() >= widget.top(),
        "{last:?} is outside {widget:?}"
    );
    // And back to the top.
    keys(&h, cx, "down");
    let first = h.bounds(cx, "action-row-1").unwrap();
    let widget = h.bounds(cx, "action-widget").unwrap();
    assert!(first.top() >= widget.top(), "{first:?} above {widget:?}");
}

fn refactor(h: &Harness, cx: &mut TestAppContext) {
    h.window
        .update(cx, |_, window, cx| {
            nv_shell::dispatch_command(
                "editor.action.refactor",
                &nv_command::Args::none(),
                window,
                cx,
            )
        })
        .unwrap();
    until(cx, "the refactorings", |cx| rows(h, cx).is_some());
}

/// A refactoring the server cannot offer is listed, greyed, when nothing else is; it does
/// nothing when chosen (`includeDisabledActions`).
#[gpui::test]
fn disabled_refactorings_are_listed_when_nothing_else_is_and_cannot_be_chosen(
    cx: &mut TestAppContext,
) {
    let h = setup(cx, &[]);
    open(&h, cx, "let stuck = 1;\n", 0);
    cursor_at(&h, cx, 5);
    refactor(&h, cx);
    assert_eq!(rows(&h, cx).unwrap(), ["# Extract", "Extract 'stuck'"]);
    keys(&h, cx, "enter");
    assert!(rows(&h, cx).is_some(), "still listed");
    assert_eq!(h.text(cx), "let stuck = 1;\n");
    h.click(cx, "action-row-1");
    assert!(rows(&h, cx).is_some(), "a click does nothing either");
}

/// A click on a group header does not reach the editor (which would move the cursor
/// behind the list and close it). The click lands on the header's own box, away from the
/// editor's cursor row, so a click that got through would move the cursor.
#[gpui::test]
fn a_click_on_a_header_does_nothing(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    open(&h, cx, "let error = 1;\n", 1);
    cursor_at(&h, cx, 6);
    open_list(&h, cx);
    let before = cursor(&h, cx);
    let header = h.bounds(cx, "action-header-0").expect("the header row");
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_click(header.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    assert!(rows(&h, cx).is_some(), "the list stays");
    assert_eq!(
        cursor(&h, cx),
        before,
        "and the editor did not see the click"
    );
    // The control: a click at the same height just left of the list does reach the editor
    // and move the cursor, so the check above can tell.
    vcx.simulate_click(
        gpui::point(header.left() - gpui::px(6.0), header.center().y),
        gpui::Modifiers::none(),
    );
    vcx.run_until_parked();
    assert_ne!(
        cursor(&h, cx),
        before,
        "a click beside the list reaches the editor"
    );
}

fn cursor(h: &Harness, cx: &mut TestAppContext) -> usize {
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.read(cx).editor().selections().primary().head
        })
        .unwrap()
}

/// `option-disabled`: `disabledForeground` text on no background, focused or not, with the
/// reason as the row's tooltip; the enabled row beside it keeps the focus look.
#[gpui::test]
fn a_disabled_row_is_greyed_unfocusable_and_says_why(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    open(&h, cx, "let stuck = 1;\n", 0);
    cursor_at(&h, cx, 5);
    refactor(&h, cx);
    let disabled_fg = h
        .window
        .update(cx, |_, _, cx| {
            nv_shell::theme_ext::color(nv_shell::ThemeExt::theme(&**cx), "disabledForeground")
        })
        .unwrap();
    let (look, reason) = h
        .window
        .update(cx, |wb, _, cx| {
            let w = wb.code_action_widget().unwrap().read(cx);
            (w.row_look(1, cx), w.tooltip_at(1).map(str::to_string))
        })
        .unwrap();
    // The first (and only) action row is focused, and still has no background.
    let (fg, bg) = look.expect("an action row");
    assert_eq!(fg, disabled_fg);
    assert_eq!(bg, None, "no focus background on a disabled row");
    assert_eq!(reason.as_deref(), Some("Nothing to extract"));
    // A hover does not move the focus onto it or give it a background.
    let row = h.bounds(cx, "action-row-1").unwrap();
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_move(row.center(), None, gpui::Modifiers::none());
    vcx.run_until_parked();
    let bg = h
        .window
        .update(cx, |wb, _, cx| {
            wb.code_action_widget()
                .unwrap()
                .read(cx)
                .row_look(1, cx)
                .unwrap()
                .1
        })
        .unwrap();
    assert_eq!(bg, None, "no hover background either");
}

/// A long reason wraps inside the hover widget's width instead of running across the window.
#[gpui::test]
fn a_long_reason_wraps_inside_a_limited_tip(cx: &mut TestAppContext) {
    // The tip needs only the theme, not a workbench.
    cx.update(nv_shell::init);
    let reason = "Cannot extract because the selection crosses a boundary. ".repeat(12);
    let (_, vcx) = cx.add_window_view(|_, _| nv_shell::code_actions::ReasonTip(reason));
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    let tip = vcx.debug_bounds("reason-tip").expect("the tip is drawn");
    assert!(tip.size.width <= gpui::px(500.0), "{:?}", tip.size);
    assert!(
        tip.size.height > gpui::px(40.0),
        "it wraps onto lines: {:?}",
        tip.size
    );
}

fn errors(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, _| {
            wb.notifications()
                .items()
                .iter()
                .map(|n| n.raw_message().to_string())
                .collect()
        })
        .unwrap()
}

/// A code action's command that nobody has, or that the server answers with an error, is
/// shown (WB 2458865: `executeCommand`'s error goes to `notificationService.error`).
#[gpui::test]
fn a_code_action_command_that_is_missing_or_fails_shows_an_error(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    open(&h, cx, "let bad = 1;\nlet fail = 2;\n", 0);
    cursor_at(&h, cx, 5);
    open_list(&h, cx);
    assert_eq!(focused(&h, cx).as_deref(), Some("Run 'no.such.command'"));
    keys(&h, cx, "enter");
    until(cx, "the missing command", |cx| {
        errors(&h, cx)
            .iter()
            .any(|e| e == "command 'no.such.command' not found")
    });
    cursor_at(&h, cx, 18);
    open_list(&h, cx);
    assert_eq!(focused(&h, cx).as_deref(), Some("Run 'fake.fail'"));
    keys(&h, cx, "enter");
    until(cx, "the server's error", |cx| {
        errors(&h, cx).iter().any(|e| e.contains("unknown command"))
    });
    assert_eq!(h.text(cx), "let bad = 1;\nlet fail = 2;\n");
}
