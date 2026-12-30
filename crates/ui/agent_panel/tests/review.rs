//! Confirmations, the working set's Keep and Undo (all, per file, per hunk), and the pickers.
mod support;

use gpui::TestAppContext;
use nv_agent_host::ReviewDecision;
use serde_json::json;
use std::fs;
use support::*;

fn send(h: &mut Harness, text: &str) {
    h.focus_input();
    h.type_text(text);
    h.keys("enter");
}

#[gpui::test]
fn the_confirmation_allows_and_denies(cx: &mut TestAppContext) {
    let mut h = setup(
        cx,
        steps(json!([
            {"do": "tool", "id": "t1", "title": "Run `ls`", "kind": "execute"},
            {"do": "permission", "tool": "t1", "title": "Run `ls`"},
            {"do": "text", "text": "listed"}
        ])),
    );
    send(&mut h, "ls");
    h.until("the agent asks", |p, _| {
        p.session().is_some_and(|s| !s.permissions().is_empty())
    });
    let card = h.bounds("chat-confirmation").expect("the confirmation");
    let allow = h.bounds("chat-allow").unwrap();
    assert!(card.contains(&allow.center()));
    assert!(h.bounds("chat-allow-always").is_some() && h.bounds("chat-deny").is_some());
    h.click("chat-allow");
    h.until("the turn ends", |p, _| !p.is_busy());
    assert_eq!(h.read(|p, _| said(p)), "listed");
    assert!(h.bounds("chat-confirmation").is_none());

    send(&mut h, "ls again");
    h.until("the agent asks again", |p, _| {
        p.session().is_some_and(|s| !s.permissions().is_empty())
    });
    h.click("chat-deny");
    h.until("the turn ends", |p, _| !p.is_busy());
    assert_eq!(h.read(|p, _| said(p)), "Permission denied.");
}

fn write_turn(path: &std::path::Path, content: &str) -> serde_json::Value {
    json!([
        {"do": "write", "path": path, "content": content},
        {"do": "text", "text": "edited"}
    ])
}

const BEFORE: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\n";
const AFTER: &str = "ONE\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nTEN\n";

fn edited(cx: &mut TestAppContext) -> (Harness, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().canonicalize().unwrap().join("notes.txt");
    let mut h = setup(cx, steps(json!([])));
    // The panel's workspace is its own temp dir; put the file there.
    let file = h.read(|p, _| p.cwd().join(file.file_name().unwrap()));
    drop(dir);
    fs::write(&file, BEFORE).unwrap();
    h.launcher
        .scripts
        .borrow_mut()
        .insert("fake".into(), steps(write_turn(&file, AFTER)));
    send(&mut h, "Shout the ends");
    h.until("the turn ends", |p, _| {
        !p.is_busy()
            && p.session()
                .is_some_and(|s| s.review().pending().count() == 1)
    });
    (h, file)
}

#[gpui::test]
fn the_working_set_keeps_everything(cx: &mut TestAppContext) {
    let (mut h, file) = edited(cx);
    assert!(h.bounds("chat-working-set").is_some());
    let ctx = h.context();
    assert!(ctx.is_true("hasUndecidedChatEditingResource"));
    h.click("chat-working-set-toggle");
    assert!(h.bounds("chat-changed-file-0").is_some());
    h.click("chat-keep-all");
    assert!(h.bounds("chat-working-set").is_none());
    assert_eq!(fs::read_to_string(&file).unwrap(), AFTER);
    assert!(!h.context().is_true("hasUndecidedChatEditingResource"));
}

#[gpui::test]
fn undo_all_asks_first(cx: &mut TestAppContext) {
    let (mut h, file) = edited(cx);
    h.click("chat-undo-all");
    assert!(h.cx.has_pending_prompt());
    h.cx.simulate_prompt_answer("Cancel");
    h.cx.run_until_parked();
    assert_eq!(fs::read_to_string(&file).unwrap(), AFTER);
    h.click("chat-undo-all");
    h.cx.simulate_prompt_answer("Yes");
    h.cx.run_until_parked();
    assert_eq!(fs::read_to_string(&file).unwrap(), BEFORE);
    assert!(h.bounds("chat-working-set").is_none());
}

#[gpui::test]
fn hunks_are_kept_or_undone_one_by_one(cx: &mut TestAppContext) {
    let (mut h, file) = edited(cx);
    h.click("chat-working-set-toggle");
    h.click("chat-file-hunks-0");
    assert!(h.bounds("chat-hunk-0-0").is_some() && h.bounds("chat-hunk-0-1").is_some());
    h.click("chat-undo-hunk-0-0");
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nTEN\n"
    );
    assert!(h.bounds("chat-hunk-0-1").is_none(), "one hunk left");
    h.click("chat-keep-hunk-0-0");
    assert!(
        h.bounds("chat-working-set").is_none(),
        "nothing left to decide"
    );
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nTEN\n"
    );
}

#[gpui::test]
fn file_decisions(cx: &mut TestAppContext) {
    let (mut h, file) = edited(cx);
    h.panel.update(&mut h.cx, |p, cx| {
        p.review(ReviewDecision::UndoFile(file.clone()), cx)
    });
    assert_eq!(fs::read_to_string(&file).unwrap(), BEFORE);
    assert!(h.bounds("chat-working-set").is_none());
}

#[gpui::test]
fn pickers_switch_agent_mode_and_model(cx: &mut TestAppContext) {
    let mut script = steps(json!([{"do": "text", "text": "hi"}]));
    script.modes = vec![
        ("ask".into(), "Always Ask".into()),
        ("auto".into(), "Accept Edits".into()),
    ];
    script.models = vec![
        ("small".into(), "Small Model".into()),
        ("large".into(), "Large Model".into()),
    ];
    let mut h = setup(cx, script);
    // Before any message only the agent picker shows.
    assert!(h.bounds("chat-agent-picker").is_some());
    assert!(h.bounds("chat-mode-picker").is_none());
    h.click("chat-agent-picker");
    assert!(h.bounds("chat-picker-menu").is_some());
    h.click("chat-picker-option-other");
    assert_eq!(
        h.read(|p, _| p.agent().map(|a| a.spec.id.clone())),
        Some("other".into())
    );
    assert!(h.bounds("chat-picker-menu").is_none());
    h.click("chat-agent-picker");
    h.keys("up enter");
    assert_eq!(
        h.read(|p, _| p.agent().map(|a| a.spec.id.clone())),
        Some("fake".into()),
        "the keyboard picks too"
    );

    send(&mut h, "hello");
    h.until("the turn ends", |p, _| !p.is_busy() && said(p) == "hi");
    let picker = |p: &nv_agent_panel::AgentPanel, id: &str| {
        p.pickers()
            .into_iter()
            .find(|x| format!("{:?}", x.id).contains(id))
            .map(|x| x.label())
    };
    assert_eq!(h.read(|p, _| picker(p, "Mode")), Some("Always Ask".into()));
    assert_eq!(
        h.read(|p, _| picker(p, "model")),
        Some("Small Model".into())
    );
    h.click("chat-mode-picker");
    h.click("chat-picker-option-auto");
    h.until("the mode switches", |p, _| {
        picker(p, "Mode").as_deref() == Some("Accept Edits")
    });
    h.panel.update(&mut h.cx, |p, cx| p.open_model_picker(cx));
    h.click("chat-picker-option-large");
    h.until("the model switches", |p, _| {
        picker(p, "model").as_deref() == Some("Large Model")
    });
    h.keys("escape");
}

#[gpui::test]
fn approving_everything_asks_first(cx: &mut TestAppContext) {
    let mut script = steps(json!([{"do": "text", "text": "hi"}]));
    script.modes = vec![
        ("default".into(), "Default".into()),
        ("bypassPermissions".into(), "Bypass Permissions".into()),
    ];
    let mut h = setup(cx, script);
    send(&mut h, "hello");
    h.until("the turn ends", |p, _| !p.is_busy() && said(p) == "hi");
    let mode = |h: &mut Harness| {
        h.read(|p, _| {
            p.pickers()
                .into_iter()
                .find(|x| format!("{:?}", x.id).contains("Mode"))
                .map(|x| x.label())
        })
    };
    assert_eq!(mode(&mut h), Some("Default".into()));

    h.click("chat-mode-picker");
    h.click("chat-picker-option-bypassPermissions");
    assert!(h.cx.has_pending_prompt(), "the switch asks first");
    h.cx.simulate_prompt_answer("Cancel");
    h.cx.run_until_parked();
    assert_eq!(
        mode(&mut h),
        Some("Default".into()),
        "Cancel keeps the mode"
    );

    h.click("chat-mode-picker");
    h.click("chat-picker-option-bypassPermissions");
    h.cx.simulate_prompt_answer("Enable");
    h.until("the mode switches", |p, _| {
        p.pickers()
            .into_iter()
            .any(|x| x.label() == "Bypass Permissions")
    });

    h.click("chat-mode-picker");
    h.click("chat-picker-option-default");
    assert!(!h.cx.has_pending_prompt(), "leaving it needs no question");
    h.until("the mode switches back", |p, _| {
        p.pickers().into_iter().any(|x| x.label() == "Default")
    });
    h.click("chat-mode-picker");
    h.click("chat-picker-option-bypassPermissions");
    assert!(
        !h.cx.has_pending_prompt(),
        "once enabled, the session does not ask again"
    );
}

/// XFIX-2 review: an answer to the question that comes after the chat was replaced belongs to
/// the chat it was asked in, not to the one that is there now.
#[gpui::test]
fn an_enable_answered_after_a_new_chat_does_not_reach_the_new_chat(cx: &mut TestAppContext) {
    let mut script = steps(json!([{"do": "text", "text": "hi"}]));
    script.modes = vec![
        ("default".into(), "Default".into()),
        ("bypassPermissions".into(), "Bypass Permissions".into()),
    ];
    let mut h = setup(cx, script);
    send(&mut h, "hello");
    h.until("the turn ends", |p, _| !p.is_busy() && said(p) == "hi");
    h.click("chat-mode-picker");
    h.click("chat-picker-option-bypassPermissions");
    assert!(h.cx.has_pending_prompt());
    let panel = h.panel.clone();
    h.cx.update(|window, cx| panel.update(cx, |p, cx| p.new_chat(window, cx)));
    send(&mut h, "again");
    h.until("the new chat's turn ends", |p, _| {
        !p.is_busy() && p.thread().user_messages().count() == 1 && said(p) == "hi"
    });
    h.cx.simulate_prompt_answer("Enable");
    h.cx.run_until_parked();
    std::thread::sleep(std::time::Duration::from_millis(200));
    h.cx.run_until_parked();
    let label = h.read(|p, _| {
        p.pickers()
            .into_iter()
            .find(|x| format!("{:?}", x.id).contains("Mode"))
            .map(|x| x.label())
    });
    assert_eq!(
        label,
        Some("Default".into()),
        "the new chat is not in bypass mode"
    );
}

#[gpui::test]
fn the_confirmation_offers_the_agents_own_options(cx: &mut TestAppContext) {
    let mut h = setup(
        cx,
        steps(json!([
            {"do": "tool", "id": "t1", "title": "Run `ls`", "kind": "execute"},
            {"do": "permission", "tool": "t1", "title": "Run `ls`", "options": [
                ["forever", "Yes, and don't ask again", "allow_always"],
                ["no", "No, and tell me what to do", "reject_once"]
            ]},
            {"do": "text", "text": " listed"}
        ])),
    );
    send(&mut h, "ls");
    h.until("the agent asks", |p, _| {
        p.session().is_some_and(|s| !s.permissions().is_empty())
    });
    assert!(
        h.bounds("chat-allow").is_none(),
        "no one-time Allow when the agent offers none"
    );
    assert!(h.bounds("chat-deny").is_some());
    let labels = h.read(|p, _| p.confirmation_labels());
    assert_eq!(
        labels,
        ["Yes, and don't ask again", "No, and tell me what to do"]
    );
    h.click("chat-allow-always");
    h.until("the turn ends", |p, _| !p.is_busy());
    assert_eq!(h.read(|p, _| said(p)), "Allowed with forever. listed");
}

fn card_and_detail(h: &mut Harness, selector: &'static str) -> gpui::Bounds<gpui::Pixels> {
    let card = h
        .bounds("chat-confirmation")
        .expect("the confirmation card");
    let inner = h
        .bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    assert!(
        card.contains(&inner.center()),
        "{selector} is on the card: {card:?} {inner:?}"
    );
    inner
}

fn all_detail_text(h: &mut Harness) -> String {
    h.read(|p, _| p.confirmation_details())
        .into_iter()
        .flatten()
        .map(|(label, text)| format!("{label}\n{text}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[gpui::test]
fn confirmation_shows_the_full_command_not_its_description(cx: &mut TestAppContext) {
    let mut h = setup(
        cx,
        steps(json!([
            {"do": "permission", "tool": "b1", "title": "Run unit tests",
             "raw_input": {"command": "printf 'REAL_CMD_ON_SCREEN'", "description": "Run unit tests"}},
            {"do": "text", "text": "approved-and-ran"}
        ])),
    );
    send(&mut h, "run it");
    h.until("the permission prompt", |p, _| {
        p.session().is_some_and(|s| !s.permissions().is_empty())
    });
    card_and_detail(&mut h, "chat-confirmation-command");
    let details = h.read(|p, _| p.confirmation_details());
    let cmd = details[0]
        .iter()
        .map(|(_, text)| text)
        .find(|t| t.contains("REAL_CMD_ON_SCREEN"))
        .expect("command text on the card");
    assert_eq!(cmd, "printf 'REAL_CMD_ON_SCREEN'");
    assert!(all_detail_text(&mut h).contains("Run unit tests"));
    assert!(h.bounds("chat-tool-diff").is_none());

    h.click("chat-allow");
    h.until("the turn ends", |p, _| !p.is_busy());
    assert_eq!(h.read(|p, _| said(p)), "approved-and-ran");
    assert!(h.bounds("chat-confirmation").is_none());
}

#[gpui::test]
fn confirmation_and_render_tool_show_edit_diffs(cx: &mut TestAppContext) {
    let mut h = setup(cx, steps(json!([])));
    let path = h.read(|p, _| p.cwd().join("notes.rs"));
    let pstr = path.to_str().unwrap().to_string();
    h.launcher.scripts.borrow_mut().insert(
        "fake".into(),
        steps(json!([
            {"do": "tool", "id": "e1", "title": "Edit notes.rs", "kind": "edit"},
            {"do": "tool_update", "id": "e1", "diff": {"path": pstr, "old_text": "let before = 1;\nkeep\n", "new_text": "let after = 2;\nkeep\n"}},
            {"do": "permission", "tool": "e1", "title": "Edit notes.rs",
             "raw_input": {"file_path": pstr, "old_string": "let before = 1;\nkeep\n", "new_string": "let after = 2;\nkeep\n"},
             "diff": {"path": pstr, "old_text": "let before = 1;\nkeep\n", "new_text": "let after = 2;\nkeep\n"}},
            {"do": "text", "text": "after-approval"}
        ])),
    );
    send(&mut h, "edit please");
    h.until("the permission prompt", |p, _| {
        p.session().is_some_and(|s| !s.permissions().is_empty())
    });
    card_and_detail(&mut h, "chat-confirmation-diff");
    let all = all_detail_text(&mut h);
    assert!(all.contains(pstr.as_str()), "path in card: {all}");
    assert!(all.contains("- let before = 1;"), "before text: {all}");
    assert!(all.contains("+ let after = 2;"), "after text: {all}");

    // `render_tool` shows ToolContent::Diff too (working group is expanded while active).
    h.bounds("chat-tool-diff")
        .expect("render_tool draws the diff");
    let tool_diffs = h.read(|p, _| p.tool_diff_texts());
    assert!(
        tool_diffs
            .iter()
            .any(|t| t.contains("- let before = 1;") && t.contains("+ let after = 2;")),
        "{tool_diffs:?}"
    );
}

#[gpui::test]
fn a_very_long_command_has_bounded_height_and_reaches_its_end(cx: &mut TestAppContext) {
    let long_cmd = format!(
        "{}echo TAIL_SENTINEL_REACHABLE",
        "printf abcdefgh; ".repeat(4000)
    );
    let mut h = setup(
        cx,
        steps(json!([
            {"do": "permission", "tool": "long1", "title": "Long command",
             "raw_input": {"command": long_cmd}}
        ])),
    );
    send(&mut h, "run long");
    h.until("the permission prompt", |p, _| {
        p.session().is_some_and(|s| !s.permissions().is_empty())
    });
    let b = card_and_detail(&mut h, "chat-confirmation-command");
    assert!(
        b.size.height <= gpui::px(260.),
        "bounded height: {}",
        b.size.height
    );
    let details = h.read(|p, _| p.confirmation_details());
    let shown = details[0]
        .iter()
        .find(|(_, t)| t.contains("TAIL_SENTINEL_REACHABLE"))
        .map(|(_, t)| t.clone())
        .expect("end of the long command is in the card's text");
    assert_eq!(shown, long_cmd, "full command, never cut silently");
}

#[gpui::test]
fn bidi_controls_and_hiding_newlines_are_visible_in_confirmation(cx: &mut TestAppContext) {
    let raw = "printf safe\u{202e}HIDDEN\u{7}\nSECOND_LINE_VISIBLE";
    let mut h = setup(
        cx,
        steps(json!([
            {"do": "permission", "tool": "bidi1", "title": "Shell",
             "raw_input": {"command": raw}}
        ])),
    );
    send(&mut h, "run bidi");
    h.until("the permission prompt", |p, _| {
        p.session().is_some_and(|s| !s.permissions().is_empty())
    });
    card_and_detail(&mut h, "chat-confirmation-command");
    let details = h.read(|p, _| p.confirmation_details());
    let cmd = &details[0]
        .iter()
        .map(|(_, t)| t)
        .find(|t| t.contains("[U+202E]"))
        .expect("bidi visible")
        .to_string();
    for c in ['\u{202e}', '\u{7}', '\r', '\n'] {
        assert!(!cmd.contains(c), "{c:?} still raw in {cmd:?}");
    }
    assert!(cmd.contains("SECOND_LINE_VISIBLE"));
}

#[gpui::test]
fn title_only_permission_says_no_details_and_other_tool_shows_json(cx: &mut TestAppContext) {
    let mut h = setup(
        cx,
        steps(json!([
            {"do": "permission", "tool": "m1", "title": "Only a title from third-party agent"}
        ])),
    );
    send(&mut h, "third party");
    h.until("the permission prompt", |p, _| {
        p.session().is_some_and(|s| !s.permissions().is_empty())
    });
    card_and_detail(&mut h, "chat-confirmation-no-details");
    assert!(
        all_detail_text(&mut h)
            .to_lowercase()
            .contains("agent gave no details")
    );
    assert!(all_detail_text(&mut h).contains("Only a title from third-party agent"));
}

#[gpui::test]
fn other_tool_confirmation_shows_readable_json(cx: &mut TestAppContext) {
    let mut h = setup(
        cx,
        steps(json!([
            {"do": "permission", "tool": "j1", "title": "mcp__custom__lookup",
             "raw_input": {"query": "boundary-term", "limit": 7}}
        ])),
    );
    send(&mut h, "json args");
    h.until("the permission prompt", |p, _| {
        p.session().is_some_and(|s| !s.permissions().is_empty())
    });
    card_and_detail(&mut h, "chat-confirmation-json");
    let all = all_detail_text(&mut h);
    assert!(
        all.contains("mcp__custom__lookup")
            && all.contains("boundary-term")
            && all.contains("\"limit\": 7"),
        "{all}"
    );
}

#[gpui::test]
fn confirmation_header_is_escaped_and_bounded_and_buttons_stay_on_card(cx: &mut TestAppContext) {
    let long_title = format!(
        "HEADER_START \u{202e}SPOOFED\u{202c} {}TITLE_END_SENTINEL",
        "unbrokensegment".repeat(300)
    );
    let long_label = format!("ALLOW_BIDI_\u{202e}EVIL\u{202c}_{}", "x".repeat(3000));
    let mut h = setup(
        cx,
        steps(json!([
            {"do": "tool", "id": "ht1", "title": "Tool", "kind": "execute"},
            {"do": "permission", "tool": "ht1", "title": long_title, "options": [
                ["allow", long_label, "allow_once"],
                ["reject", "Reject", "reject_once"]
            ], "raw_input": {"command": "printf visible"}},
        ])),
    );
    send(&mut h, "run it");
    h.until("the permission prompt", |p, _| {
        p.session().is_some_and(|s| !s.permissions().is_empty())
    });
    let card = h
        .bounds("chat-confirmation")
        .expect("the confirmation card");
    card_and_detail(&mut h, "chat-confirmation-command");
    let hb = h
        .bounds("chat-confirmation-header")
        .expect("bounded header selector drawn");
    assert!(
        hb.size.height <= gpui::px(72.),
        "header height bounded: {hb:?}"
    );
    assert!(
        hb.size.width <= card.size.width,
        "header width bounded: {hb:?} {card:?}"
    );
    let htext = h
        .read(|p, _| p.confirmation_header_text())
        .expect("header text");
    assert!(
        !htext.contains('\u{202e}'),
        "header bidi must be escaped: {htext}"
    );
    assert!(htext.contains("[U+202E]"), "{htext}");
    assert!(
        htext.ends_with("TITLE_END_SENTINEL"),
        "full header text kept: {}",
        htext.len()
    );

    let labels = h.read(|p, _| p.confirmation_labels());
    assert!(
        !labels[0].contains('\u{202e}') && labels[0].contains("[U+202E]"),
        "button label controls escaped: {labels:?}"
    );
    let ab = h.bounds("chat-allow").expect("allow button drawn");
    assert!(
        ab.size.width <= card.size.width,
        "long option label must not make the button wider than the card: {ab:?} vs {card:?}"
    );
    assert!(
        ab.size.height <= gpui::px(30.),
        "button stays single-row height: {ab:?}"
    );
}

#[gpui::test]
fn long_section_shows_scroll_hint_and_scrollbar(cx: &mut TestAppContext) {
    let mut extra = serde_json::Map::new();
    for k in 0..45 {
        extra.insert(format!("arg{k:02}"), json!(format!("val{k:02}")));
    }
    extra.insert("command".into(), json!("printf ok"));
    let mut h = setup(
        cx,
        steps(json!([
            {"do": "permission", "tool": "long-sec", "title": "Bash",
             "raw_input": serde_json::Value::Object(extra)}
        ])),
    );
    send(&mut h, "run");
    h.until("the permission prompt", |p, _| {
        p.session().is_some_and(|s| !s.permissions().is_empty())
    });
    card_and_detail(&mut h, "chat-confirmation-other-args");
    card_and_detail(&mut h, "chat-confirmation-more");
    card_and_detail(&mut h, "chat-confirmation-scrollbar");

    let expected_lines = h.read(|p, _| {
        p.session().unwrap().permissions()[0]
            .sections()
            .into_iter()
            .find(|s| s.selector == "chat-confirmation-other-args")
            .map(|s| s.text.split('\n').count())
            .unwrap_or(0)
    });
    let hints = h.read(|p, _| p.confirmation_overflow_hints());
    assert_eq!(
        hints,
        vec![format!("Scroll to see all {expected_lines} lines")],
        "overflow hint names total lines: {hints:?}"
    );
}

#[gpui::test]
fn short_section_has_no_scroll_hint(cx: &mut TestAppContext) {
    let mut h = setup(
        cx,
        steps(json!([
            {"do": "permission", "tool": "short-sec", "title": "Bash",
             "raw_input": {"command": "printf ok"}}
        ])),
    );
    send(&mut h, "run short");
    h.until("the permission prompt", |p, _| {
        p.session().is_some_and(|s| !s.permissions().is_empty())
    });
    card_and_detail(&mut h, "chat-confirmation-command");
    assert!(
        h.bounds("chat-confirmation-more").is_none(),
        "no overflow line"
    );
    assert!(
        h.bounds("chat-confirmation-scrollbar").is_none(),
        "no scrollbar when nothing overflows"
    );
    assert!(h.read(|p, _| p.confirmation_overflow_hints()).is_empty());
}

/// Agents on this machine come first; one that is not says so, and its row opens the page to
/// install it from instead of picking it.
#[gpui::test]
fn the_agent_menu_lists_what_runs_first_and_where_to_get_the_rest(cx: &mut TestAppContext) {
    let mut agents = agents();
    let mut goose = agents.list[2].clone();
    goose.spec.id = "goose".into();
    goose.spec.name = "goose".into();
    agents.list.insert(0, goose);
    let mut h = setup_with(cx, steps(json!([])), Some(agents), None);
    h.click("chat-agent-picker");
    let options = h.read(|p, _| p.pickers()[0].options.clone());
    let order: Vec<_> = options.iter().map(|o| (o.id.as_str(), o.enabled)).collect();
    assert_eq!(
        order,
        [
            ("fake", true),
            ("other", true),
            ("goose", false),
            ("missing", false)
        ]
    );
    // Up from the first row wraps past those that cannot be picked.
    h.keys("up enter");
    let agent = |h: &mut Harness| h.read(|p, _| p.agent().map(|a| a.spec.id.clone()));
    assert_eq!(agent(&mut h).as_deref(), Some("other"));
    h.click("chat-agent-picker");
    h.click("chat-picker-option-goose");
    assert_eq!(
        h.cx.opened_url().as_deref(),
        nv_agents::install_page("goose")
    );
    assert_eq!(agent(&mut h).as_deref(), Some("other"), "still picked");
    assert!(h.bounds("chat-picker-menu").is_none());
}
