//! The Output panel: channels, the filter, the scroll lock and the commands (P7D-T6).
use crate::support;

use gpui::TestAppContext;
use nv_output::{ChannelGroup, ChannelId, ChannelKind, LogLevel};
use nv_shell::panel::PanelView;
use support::{Harness, setup};

fn id(s: &str) -> ChannelId {
    ChannelId(s.into())
}

fn run(h: &Harness, cx: &mut TestAppContext, command: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(command, window, cx))
        .unwrap();
    cx.run_until_parked();
}

/// A channel `name` with `lines` plain lines, shown in the open Output panel.
fn show_channel(h: &Harness, cx: &mut TestAppContext, name: &str, lines: &[&str]) {
    let channel = id(name);
    h.window
        .update(cx, |wb, window, cx| {
            wb.output_hub().lock().unwrap().channel(
                channel.clone(),
                name,
                ChannelKind::Log,
                ChannelGroup::Extension,
            );
            for line in lines {
                wb.output_log(&channel, LogLevel::Info, line, cx);
            }
            wb.panel_visible = true;
            wb.panel_view = PanelView::Output;
            wb.show_output_channel(&channel, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
}

/// Draw twice: the second frame applies the scroll the first one asked for.
fn draw(h: &Harness, cx: &mut TestAppContext) {
    let _ = h.bounds(cx, "panel-card");
    let _ = h.bounds(cx, "panel-card");
}

fn at_end(h: &Harness, cx: &mut TestAppContext) -> bool {
    draw(h, cx);
    h.window.update(cx, |wb, _, _| wb.output_at_end()).unwrap()
}

fn shown(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    draw(h, cx);
    h.window
        .update(cx, |wb, _, _| wb.output_visible_text())
        .unwrap()
}

fn active(h: &Harness, cx: &mut TestAppContext) -> Option<ChannelId> {
    h.window
        .update(cx, |wb, _, _| wb.output.active.clone())
        .unwrap()
}

fn lock(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window
        .update(cx, |wb, _, _| wb.output.scroll_lock)
        .unwrap()
}

fn many(count: usize) -> Vec<String> {
    (0..count).map(|i| format!("line {i}")).collect()
}

#[gpui::test]
fn the_output_tab_shows_the_active_channel_and_follows_appends(cx: &mut TestAppContext) {
    let h = setup(cx);
    show_channel(&h, cx, "alpha", &["first"]);
    let text = shown(&h, cx);
    assert!(text.iter().any(|l| l.contains("first")), "{text:?}");
    // Enough lines to scroll: the view follows the end.
    let lines = many(200);
    h.window
        .update(cx, |wb, _, cx| {
            for l in &lines {
                wb.output_log(&id("alpha"), LogLevel::Info, l, cx);
            }
        })
        .unwrap();
    cx.run_until_parked();
    let text = shown(&h, cx);
    assert!(text.iter().any(|l| l.contains("line 199")), "{text:?}");
    assert!(!text.iter().any(|l| l.contains("first")));
    assert!(at_end(&h, cx));
}

#[gpui::test]
fn a_click_above_the_last_line_locks_scrolling_and_the_last_line_unlocks_it(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let lines = many(5);
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    show_channel(&h, cx, "alpha", &refs);
    assert!(!lock(&h, cx));
    h.assert_row_fills(cx, "output-line-1", "output-view", 0.);
    h.click(cx, "output-line-1");
    assert!(lock(&h, cx), "a click above the last line locks");
    // A locked view stays where it is when lines arrive.
    h.window
        .update(cx, |wb, _, cx| {
            for i in 0..200 {
                wb.output_log(&id("alpha"), LogLevel::Info, &format!("more {i}"), cx);
            }
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!at_end(&h, cx));
    // Toggle Auto Scrolling flips it; the title action's icon follows.
    run(&h, cx, "workbench.output.action.toggleAutoScroll");
    assert!(!lock(&h, cx));
    assert!(at_end(&h, cx));
    h.window
        .update(cx, |wb, window, cx| wb.output_click_line(0, window, cx))
        .unwrap();
    assert!(lock(&h, cx));
    h.window
        .update(cx, |wb, window, cx| {
            wb.output_click_line(usize::MAX, window, cx)
        })
        .unwrap();
    assert!(!lock(&h, cx), "a click in the last line unlocks");
}

#[gpui::test]
fn with_smart_scroll_off_clicks_do_not_lock(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, r#"{ "output.smartScroll.enabled": false }"#).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
    let lines = many(5);
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    show_channel(&h, cx, "alpha", &refs);
    h.click(cx, "output-line-1");
    assert!(!lock(&h, cx));
    // The title action still toggles it.
    run(&h, cx, "workbench.output.action.toggleAutoScroll");
    assert!(lock(&h, cx));
}

#[gpui::test]
fn clear_output_empties_only_the_active_channel(cx: &mut TestAppContext) {
    let h = setup(cx);
    show_channel(&h, cx, "beta", &["keep me"]);
    show_channel(&h, cx, "alpha", &["drop me"]);
    run(&h, cx, "workbench.output.action.clearOutput");
    assert!(shown(&h, cx).is_empty());
    let kept = h
        .window
        .update(cx, |wb, _, _| {
            wb.output_hub()
                .lock()
                .unwrap()
                .get(&id("beta"))
                .unwrap()
                .len()
        })
        .unwrap();
    assert_eq!(kept, 1);
}

#[gpui::test]
fn show_output_channels_lists_extension_channels_first_and_picking_one_switches(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    h.window
        .update(cx, |wb, _, _| {
            let shared = wb.output_hub();
            let mut hub = shared.lock().unwrap();
            hub.channel(id("zed"), "Zed", ChannelKind::Log, ChannelGroup::Extension);
            hub.channel(id("tasks"), "Tasks", ChannelKind::Plain, ChannelGroup::Core);
            hub.channel(id("abc"), "Abc", ChannelKind::Log, ChannelGroup::Extension);
        })
        .unwrap();
    run(&h, cx, "workbench.action.showOutputChannels");
    let (placeholder, labels) = h
        .window
        .update(cx, |wb, _, cx| {
            let q = wb.quick.as_ref().unwrap().picker.read(cx);
            (
                q.placeholder(cx).to_string(),
                q.items()
                    .iter()
                    .map(|i| i.label.clone())
                    .collect::<Vec<_>>(),
            )
        })
        .unwrap();
    assert_eq!(placeholder, "Select Output Channel");
    let pos = |name: &str| labels.iter().position(|l| l == name).unwrap();
    assert!(pos("Zed") < pos("Abc"), "registration order: {labels:?}");
    assert!(
        pos("Zed") < pos("Tasks") && pos("Abc") < pos("Tasks"),
        "{labels:?}"
    );
    // Picking "Tasks" switches the view to it.
    cx.simulate_input(h.any, "Tasks");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(active(&h, cx), Some(id("tasks")));
    assert!(h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
    assert_eq!(
        h.window.update(cx, |wb, _, _| wb.panel_view).unwrap(),
        PanelView::Output
    );
}

#[gpui::test]
fn the_filter_hides_non_matching_lines_and_escape_clears_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    show_channel(
        &h,
        cx,
        "alpha",
        &["fetch origin", "fetch progress 50%", "pull origin"],
    );
    h.window
        .update(cx, |wb, window, cx| {
            wb.focus_output_filter(window, cx);
            wb.set_output_filter("fetch,!progress", cx);
        })
        .unwrap();
    cx.run_until_parked();
    let text = shown(&h, cx);
    assert!(
        text.len() == 1 && text[0].ends_with("[info] fetch origin"),
        "{text:?}"
    );
    assert!(h.context_true(cx, "outputFilterFocus"));
    assert_eq!(
        h.resolves(cx, "escape").as_deref(),
        Some("workbench.actions.workbench.panel.output.clearFilterText")
    );
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert_eq!(shown(&h, cx).len(), 3);
    assert!(
        h.window
            .update(cx, |wb, _, cx| wb.output_filter_text(cx).is_empty())
            .unwrap()
    );
}

#[gpui::test]
fn the_level_toggles_hide_levelled_lines_but_not_plain_ones(cx: &mut TestAppContext) {
    let h = setup(cx);
    show_channel(&h, cx, "alpha", &[]);
    h.window
        .update(cx, |wb, _, cx| {
            wb.output_log(&id("alpha"), LogLevel::Debug, "a debug line", cx);
            wb.output_log(&id("alpha"), LogLevel::Info, "an info line", cx);
            wb.output_hub()
                .lock()
                .unwrap()
                .append_text(&id("alpha"), b"plain\n");
            cx.notify();
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(shown(&h, cx).len(), 3);
    run(
        &h,
        cx,
        "workbench.actions.workbench.panel.output.toggle.debug",
    );
    let text = shown(&h, cx);
    assert_eq!(text.len(), 2, "{text:?}");
    assert!(text.iter().any(|l| l == "plain"));
    assert!(h.context_true(cx, "output.filter.info"));
    assert!(!h.context_true(cx, "output.filter.debug"));
    run(
        &h,
        cx,
        "workbench.actions.workbench.panel.output.toggle.debug",
    );
    assert_eq!(shown(&h, cx).len(), 3);
}

#[gpui::test]
fn a_channel_that_gets_a_million_lines_renders_without_building_them_all(cx: &mut TestAppContext) {
    let h = setup(cx);
    show_channel(&h, cx, "alpha", &[]);
    h.window
        .update(cx, |wb, _, cx| {
            {
                let shared = wb.output_hub();
                let mut hub = shared.lock().unwrap();
                let mut chunk = String::new();
                for i in 0..1_000_000 {
                    chunk.push_str(&format!("l{i}\n"));
                    if chunk.len() > 1 << 20 {
                        hub.append_text(&id("alpha"), chunk.as_bytes());
                        chunk.clear();
                    }
                }
                hub.append_text(&id("alpha"), chunk.as_bytes());
            }
            cx.notify();
        })
        .unwrap();
    cx.run_until_parked();
    draw(&h, cx);
    let (rows, shown) = h
        .window
        .update(cx, |wb, _, _| {
            (wb.output_max_rendered_rows(), wb.output_shown_count())
        })
        .unwrap();
    assert!(
        shown > 10_000,
        "the channel keeps what its bound allows: {shown}"
    );
    assert!(rows > 0 && rows < 200, "rendered {rows} rows");
}

#[gpui::test]
fn the_filter_text_is_parsed_when_it_changes_not_every_frame(cx: &mut TestAppContext) {
    let h = setup(cx);
    h.window
        .update(cx, |wb, _, _| {
            wb.output.filter = "alpha".into();
            for _ in 0..5 {
                wb.output_shown_count();
            }
        })
        .unwrap();
    let parses = h
        .window
        .update(cx, |wb, _, _| wb.output_filter_parses())
        .unwrap();
    assert_eq!(parses, 1, "five frames, one text");
    h.window
        .update(cx, |wb, _, _| {
            wb.output.filter = "beta".into();
            wb.output_shown_count();
            wb.output_shown_count();
        })
        .unwrap();
    let parses = h
        .window
        .update(cx, |wb, _, _| wb.output_filter_parses())
        .unwrap();
    assert_eq!(parses, 2);
}

#[gpui::test]
fn the_command_ids_are_registered_with_the_right_titles(cx: &mut TestAppContext) {
    let _h = setup(cx);
    let want = [
        ("workbench.output.action.clearOutput", "Clear Output"),
        (
            "workbench.output.action.toggleAutoScroll",
            "Toggle Auto Scrolling",
        ),
        (
            "workbench.action.openActiveLogOutputFile",
            "Open Output in Editor",
        ),
        (
            "workbench.action.showOutputChannels",
            "Show Output Channels...",
        ),
        (
            "workbench.output.action.switchBetweenOutputs",
            "Switch Output",
        ),
        (
            "workbench.actions.workbench.panel.output.clearFilterText",
            "Clear filters text",
        ),
        (
            "workbench.actions.workbench.panel.output.toggle.trace",
            "Trace",
        ),
        (
            "workbench.actions.workbench.panel.output.toggle.debug",
            "Debug",
        ),
        (
            "workbench.actions.workbench.panel.output.toggle.info",
            "Info",
        ),
        (
            "workbench.actions.workbench.panel.output.toggle.warn",
            "Warning",
        ),
        (
            "workbench.actions.workbench.panel.output.toggle.error",
            "Error",
        ),
    ];
    cx.update(|cx| {
        let reg = &cx.global::<nv_shell::Commands>().0;
        for (command, title) in want {
            let entry = reg
                .get(command)
                .unwrap_or_else(|| panic!("{command} is not registered"));
            assert_eq!(entry.meta.title, title, "{command}");
        }
    });
}

#[gpui::test]
fn open_output_in_editor_opens_a_read_only_document_of_the_channel(cx: &mut TestAppContext) {
    let h = setup(cx);
    show_channel(&h, cx, "alpha", &["one", "two"]);
    run(&h, cx, "workbench.action.openActiveLogOutputFile");
    let (text, read_only) = h
        .window
        .update(cx, |wb, _, cx| {
            let doc = wb.active_document().expect("a document is open");
            let ed = doc.primary_view().read(cx).editor();
            (ed.rope().to_string(), ed.options.read_only)
        })
        .unwrap();
    assert!(
        text.contains("[info] one\n") && text.contains("[info] two\n"),
        "{text:?}"
    );
    assert!(read_only);
}

#[gpui::test]
fn the_filter_button_opens_the_level_toggles_checked_by_their_state(cx: &mut TestAppContext) {
    use nv_widgets::context_menu::Entry;
    let h = setup(cx);
    show_channel(&h, cx, "alpha", &["one"]);
    run(
        &h,
        cx,
        "workbench.actions.workbench.panel.output.toggle.debug",
    );
    draw(&h, cx);
    h.click(cx, "output-filter-menu");
    let rows: Vec<(String, bool)> = h
        .window
        .update(cx, |wb, _, cx| wb.context_menu_entries(cx))
        .unwrap()
        .expect("the menu is open")
        .into_iter()
        .filter_map(|e| match e {
            Entry::Item(i) => Some((i.label.to_string(), i.checked)),
            _ => None,
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("Trace".to_string(), true),
            ("Debug".to_string(), false),
            ("Info".to_string(), true),
            ("Warning".to_string(), true),
            ("Error".to_string(), true),
        ]
    );
}
