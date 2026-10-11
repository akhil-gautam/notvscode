//! The markers and Git providers behind a tab's decoration, merged with the file provider:
//! the fake language server publishes diagnostics, a real repository gives Git's status.
use crate::support;

use gpui::TestAppContext;
use nv_shell::tab_decorations::{Badge, RenderedDecoration, TabDecoration};
use support::Harness;
use support::fake::{set_text, setup, until};
use support::git::{commit_all, init_repo, open_folder};

fn deco(h: &Harness, cx: &mut TestAppContext) -> Option<TabDecoration> {
    h.window
        .update(cx, |wb, _, cx| {
            let id = wb.active_document().unwrap().id;
            wb.tab_decoration(id, cx)
        })
        .unwrap()
}

fn rendered(h: &Harness, cx: &mut TestAppContext) -> Option<RenderedDecoration> {
    h.window
        .update(cx, |wb, _, cx| {
            let id = wb.active_document().unwrap().id;
            wb.rendered_decoration(id, cx)
        })
        .unwrap()
}

fn badge_text(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    match deco(h, cx)?.badge? {
        Badge::Text(t) => Some(t),
        Badge::Icon(i) => Some(format!("icon:{i}")),
    }
}

fn set_settings(h: &Harness, cx: &mut TestAppContext, json: &str) {
    h.window
        .update(cx, |wb, _, cx| {
            wb.settings.set_user(Some(json)).unwrap();
            cx.notify();
        })
        .unwrap();
    cx.run_until_parked();
}

/// Opens `name` with `text` and waits until the server reported `problems` of them.
fn open_with_problems(
    h: &Harness,
    cx: &mut TestAppContext,
    name: &str,
    text: &str,
    problems: usize,
) {
    let p = h.file(name, text);
    h.open(cx, &p);
    until(cx, "diagnostics", |cx| {
        support::fake::counts(h, cx).total() >= problems
    });
}

#[gpui::test]
fn a_tab_with_one_error_shows_a_red_one(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    open_with_problems(&h, cx, "a.rs", "error\n", 1);
    let d = deco(&h, cx).expect("a decoration");
    assert_eq!(d.badge, Some(Badge::Text("1".into())));
    assert_eq!(d.color, Some("list.errorForeground"));
    assert_eq!(d.tooltip.as_deref(), Some("1 problem in this file"));
}

#[gpui::test]
fn twelve_errors_show_nine_plus(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    open_with_problems(&h, cx, "a.rs", &"error ".repeat(12), 12);
    assert_eq!(badge_text(&h, cx).as_deref(), Some("9+"));
    assert_eq!(
        deco(&h, cx).unwrap().tooltip.as_deref(),
        Some("12 problems in this file")
    );
}

#[gpui::test]
fn a_warning_only_tab_is_yellow(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    open_with_problems(&h, cx, "a.rs", "warning warning\n", 2);
    let d = deco(&h, cx).unwrap();
    assert_eq!(d.color, Some("list.warningForeground"));
    assert_eq!(d.badge, Some(Badge::Text("2".into())));
}

#[gpui::test]
fn infos_and_hints_do_not_decorate(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    // The status bar counts infos, so wait for them; hints are not counted at all.
    open_with_problems(&h, cx, "a.rs", "info hint info\n", 2);
    assert_eq!(deco(&h, cx), None);
}

#[gpui::test]
fn clearing_the_diagnostics_clears_the_badge(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    open_with_problems(&h, cx, "a.rs", "error\n", 1);
    assert_eq!(badge_text(&h, cx).as_deref(), Some("1"));
    set_text(&h, cx, "fine\n");
    until(cx, "the diagnostics to clear", |cx| {
        support::fake::counts(&h, cx).total() == 0
    });
    assert_eq!(deco(&h, cx), None);
}

/// A repository with `a.rs` committed as `ok`; the folder is open and the status read.
fn repo_window(cx: &mut TestAppContext) -> Harness {
    let h = setup(cx, &[]);
    init_repo(&h.dir);
    h.file("a.rs", "ok\n");
    h.file("t.rs", "tracked\n");
    commit_all(&h.dir, "first");
    open_folder(&h, cx, &h.dir);
    h
}

fn wait_status(h: &Harness, cx: &mut TestAppContext, changes: usize) {
    until(cx, "the repository's status", |cx| {
        h.window
            .update(cx, |wb, _, _| {
                wb.scm.state().is_some_and(|s| {
                    s.index.len() + s.working_tree.len() + s.merge.len() == changes
                })
            })
            .unwrap()
    });
}

#[gpui::test]
fn a_modified_tracked_file_shows_m_in_the_modified_colour(cx: &mut TestAppContext) {
    let h = repo_window(cx);
    h.file("a.rs", "changed\n");
    let p = h.dir.join("a.rs");
    h.open(cx, &p);
    h.window
        .update(cx, |wb, window, cx| wb.refresh_scm(window, cx))
        .unwrap();
    wait_status(&h, cx, 1);
    let d = deco(&h, cx).unwrap();
    assert_eq!(d.badge, Some(Badge::Text("M".into())));
    assert_eq!(d.color, Some("gitDecoration.modifiedResourceForeground"));
    assert_eq!(d.tooltip.as_deref(), Some("Modified"));
}

#[gpui::test]
fn an_untracked_file_shows_u(cx: &mut TestAppContext) {
    let h = repo_window(cx);
    let p = h.file("new.rs", "fresh\n");
    h.open(cx, &p);
    h.window
        .update(cx, |wb, window, cx| wb.refresh_scm(window, cx))
        .unwrap();
    wait_status(&h, cx, 1);
    let d = deco(&h, cx).unwrap();
    assert_eq!(d.badge, Some(Badge::Text("U".into())));
    assert_eq!(d.color, Some("gitDecoration.untrackedResourceForeground"));
}

/// `a.rs` is modified on disk (`error` where the commit had `ok`) and open: one error and `M`.
fn errored_modified(cx: &mut TestAppContext) -> Harness {
    let h = repo_window(cx);
    let p = h.file("a.rs", "error\n");
    h.open(cx, &p);
    until(cx, "diagnostics", |cx| {
        support::fake::counts(&h, cx).total() == 1
    });
    h.window
        .update(cx, |wb, window, cx| wb.refresh_scm(window, cx))
        .unwrap();
    wait_status(&h, cx, 1);
    h
}

#[gpui::test]
fn a_file_with_errors_and_a_git_change_reads_one_comma_m(cx: &mut TestAppContext) {
    let h = errored_modified(cx);
    let d = deco(&h, cx).unwrap();
    assert_eq!(d.badge, Some(Badge::Text("1, M".into())));
    assert_eq!(d.color, Some("list.errorForeground"));
    assert_eq!(
        d.tooltip.as_deref(),
        Some("1 problem in this file \u{2022} Modified")
    );
}

#[gpui::test]
fn turning_decorations_colors_off_keeps_badges_and_the_reverse(cx: &mut TestAppContext) {
    let h = errored_modified(cx);
    let on = rendered(&h, cx).unwrap();
    assert_eq!(on.color, Some("list.errorForeground"));
    assert_eq!(on.badge, Some(Badge::Text("1, M".into())));
    set_settings(&h, cx, r#"{"workbench.editor.decorations.colors": false}"#);
    let r = rendered(&h, cx).unwrap();
    assert_eq!(
        (r.color, r.badge.clone()),
        (None, Some(Badge::Text("1, M".into())))
    );
    set_settings(&h, cx, r#"{"workbench.editor.decorations.badges": false}"#);
    let r = rendered(&h, cx).unwrap();
    assert_eq!((r.color, r.badge), (Some("list.errorForeground"), None));
    // The tooltip stays either way.
    assert!(r.tooltip.is_some());
}

#[gpui::test]
fn turning_problems_decorations_off_removes_only_the_marker_part(cx: &mut TestAppContext) {
    let h = errored_modified(cx);
    set_settings(&h, cx, r#"{"problems.decorations.enabled": false}"#);
    let d = deco(&h, cx).unwrap();
    assert_eq!(d.badge, Some(Badge::Text("M".into())));
    assert_eq!(d.color, Some("gitDecoration.modifiedResourceForeground"));
    // `problems.visibility` off does the same.
    set_settings(&h, cx, r#"{"problems.visibility": false}"#);
    assert_eq!(badge_text(&h, cx).as_deref(), Some("M"));
}

#[gpui::test]
fn turning_git_decorations_off_removes_only_the_git_part(cx: &mut TestAppContext) {
    let h = errored_modified(cx);
    set_settings(&h, cx, r#"{"git.decorations.enabled": false}"#);
    let d = deco(&h, cx).unwrap();
    assert_eq!(d.badge, Some(Badge::Text("1".into())));
    assert_eq!(d.color, Some("list.errorForeground"));
}

#[gpui::test]
fn the_tab_tooltip_ends_with_the_decoration_tooltip(cx: &mut TestAppContext) {
    let h = errored_modified(cx);
    let title = h
        .window
        .update(cx, |wb, _, cx| {
            let id = wb.active_document().unwrap().id;
            wb.tab_decoration_title(id, cx)
        })
        .unwrap()
        .expect("a tooltip");
    assert!(
        title.starts_with(&h.dir.join("a.rs").display().to_string()),
        "{title}"
    );
    assert!(
        title.ends_with(" \u{2022} 1 problem in this file \u{2022} Modified"),
        "{title}"
    );
}

#[gpui::test]
fn a_deleted_errored_file_shows_one_in_red_with_strikethrough(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    open_with_problems(&h, cx, "a.rs", "error\n", 1);
    h.window
        .update(cx, |wb, _, cx| {
            for d in &mut wb.documents {
                d.deleted = true;
            }
            cx.notify();
        })
        .unwrap();
    let d = deco(&h, cx).unwrap();
    assert_eq!(d.badge, Some(Badge::Text("1".into())));
    assert_eq!(d.color, Some("list.errorForeground"));
    assert!(d.strikethrough);
    assert_eq!(
        d.tooltip.as_deref(),
        Some("1 problem in this file \u{2022} Deleted")
    );
}

#[gpui::test]
fn the_open_editors_row_uses_the_same_decoration(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    open_with_problems(&h, cx, "a.rs", "error\n", 1);
    h.window
        .update(cx, |wb, _, cx| wb.set_open_editors_visible(true, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(h.bounds(cx, "open-editors-badge-0").is_some());
    assert!(h.bounds(cx, "tab-badge-0").is_some());
}

#[gpui::test]
fn decoration_changes_repaint_the_tab_without_a_reopen(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fine\n");
    h.open(cx, &p);
    support::fake::ready(&h, cx);
    assert!(h.bounds(cx, "tab-badge-0").is_none());
    set_text(&h, cx, "error\n");
    until(cx, "the badge to appear", |cx| {
        h.bounds(cx, "tab-badge-0").is_some()
    });
    set_text(&h, cx, "fine\n");
    until(cx, "the badge to go", |cx| {
        h.bounds(cx, "tab-badge-0").is_none()
    });
}
