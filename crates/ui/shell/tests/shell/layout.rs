//! The floating-cards layout at VS Code's reference size, and the window-activation colours.
use crate::support;

use gpui::{Bounds, Pixels, TestAppContext, VisualTestContext, WindowVisibility, px, size};
use nv_shell::layout::{self, ShellColors};
use nv_theme::Theme;
use support::setup;

fn rect(b: Bounds<Pixels>) -> [f32; 4] {
    [
        f32::from(b.origin.x),
        f32::from(b.origin.y),
        f32::from(b.origin.x + b.size.width),
        f32::from(b.origin.y + b.size.height),
    ]
}

#[test]
fn dark_2026_chrome_colors_follow_window_activation() {
    let t = Theme::dark_2026();
    let active = ShellColors::resolve(&t, true);
    let inactive = ShellColors::resolve(&t, false);
    assert_eq!(active.shell.to_hex(), "#191a1b");
    assert_eq!(inactive.shell.to_hex(), "#121314");
    assert_eq!(active.title_opacity, 1.);
    assert_eq!(inactive.title_opacity, 0.6);
    assert_eq!(active.command_center_border.to_hex(), "#2e3031");
    assert_eq!(inactive.command_center_border.to_hex(), "#8c8c8c40");
    assert_eq!(inactive.command_center_foreground.to_hex(), "#8c8c8c");
    assert_eq!(active.card_border.to_hex(), "#242526");
    assert_eq!(active.activity_bar_border.to_hex(), "#252526");
    assert_eq!(inactive.list_selection_background.to_hex(), "#2c2d2e");
    assert_eq!(inactive.card_border, active.card_border);
}

/// `fg` at `opacity` over `bg`, as the compositor blends the title bar's content.
fn over(fg: nv_theme::Rgba, opacity: f32, bg: nv_theme::Rgba) -> String {
    let a = fg.a * opacity;
    let mix = |f: f32, b: f32| f * a + b * (1. - a);
    nv_theme::Rgba {
        r: mix(fg.r, bg.r),
        g: mix(fg.g, bg.g),
        b: mix(fg.b, bg.b),
        a: 1.,
    }
    .to_hex()
}

#[test]
fn disabled_back_and_forward_composite_to_the_measured_grey() {
    let inactive = ShellColors::resolve(&Theme::dark_2026(), false);
    assert_eq!(inactive.disabled_foreground.to_hex(), "#555555");
    // vscode-file.png: the back/forward glyphs peak at #3a3b3b (inactive window).
    assert_eq!(
        over(
            inactive.disabled_foreground,
            inactive.title_opacity,
            inactive.shell
        ),
        "#3a3b3b"
    );
}

#[test]
fn a_theme_without_modern_ui_keys_falls_back_to_the_title_bar() {
    let t = Theme::from_json(
        "t",
        r##"{ "type": "dark", "colors": {
            "titleBar.activeBackground": "#102030", "titleBar.inactiveBackground": "#405060" } }"##,
        &|_| None,
    )
    .unwrap();
    // The registry default for modernUI.shellBackground is itself titleBar.activeBackground.
    assert_eq!(ShellColors::resolve(&t, true).shell.to_hex(), "#102030");
    assert_eq!(ShellColors::resolve(&t, false).shell.to_hex(), "#405060");
}

#[test]
fn command_center_is_38vw_up_to_600() {
    assert_eq!(layout::command_center_width(1440.), 547.2);
    assert_eq!(layout::command_center_width(2000.), 600.);
}

#[test]
fn part_titles_are_label1_semibold() {
    // `.modern-ui.monaco-workbench .part>.title>.title-label h2{font-size:
    // var(--vscode-fontSize-label1);font-weight:var(--vscode-fontWeight-semiBold)}`, with
    // `fontSize.label1` 12px and `fontWeight.semiBold` 600.
    assert_eq!(layout::PANE_TITLE_FONT, 12.);
    assert_eq!(layout::PANE_TITLE_WEIGHT, gpui::FontWeight::SEMIBOLD);
}

#[test]
fn panel_tab_labels_are_body1_regular() {
    // The panel's title is its composite bar: `.modern-ui-tabs .pane-composite-part>:is(
    // .title,.header-or-footer)>.composite-bar-container>.composite-bar>.monaco-action-bar
    // .action-item:not(.icon) .action-label{font-size:var(--vscode-fontSize-body1);
    // font-weight:var(--vscode-fontWeight-regular);line-height:22px}`, with `fontSize.body1`
    // 13px and `fontWeight.regular` 400.
    assert_eq!(layout::tokens::FONT_SIZE_BODY1, 13.);
    assert_eq!(
        layout::tokens::FONT_WEIGHT_REGULAR,
        gpui::FontWeight::NORMAL
    );
    let mut label = nv_shell::parts::panel_tab_label("Terminal", gpui::white());
    let text = &gpui::Styled::style(&mut label).text;
    assert_eq!(text.font_size, Some(px(13.).into()));
    assert_eq!(text.font_weight, Some(gpui::FontWeight::NORMAL));
    assert_eq!(text.line_height, Some(px(22.).into()));
}

#[gpui::test]
fn the_panel_draws_its_tab_label(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-j");
    cx.run_until_parked();
    let label = rect(
        h.bounds(cx, "panel-tab-terminal")
            .expect("the Terminal tab label"),
    );
    assert_eq!(label[3] - label[1], 22., "line-height 22px: {label:?}");
}

#[gpui::test]
fn the_cards_sit_where_vs_code_puts_them(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("main.rs", "fn main() {\n    println!(\"hello\");\n}\n");
    h.open(cx, &p);
    let (w, hgt) = layout::REFERENCE_WINDOW;
    VisualTestContext::from_window(h.any, cx).simulate_resize(size(px(w), px(hgt)));
    let r = |cx: &mut TestAppContext, s: &'static str| {
        rect(h.bounds(cx, s).unwrap_or_else(|| panic!("{s} not drawn")))
    };
    assert_eq!(r(cx, "title-bar"), [0., 0., 1440., 35.]);
    assert_eq!(r(cx, "left-card"), [4., 35., 348., 868.]);
    assert_eq!(r(cx, "activity-bar"), [4., 35., 48., 868.]);
    assert_eq!(r(cx, "editor-card"), [352., 35., 1140., 868.]);
    assert_eq!(r(cx, "aux-card"), [1144., 35., 1436., 868.]);
    // `StatusbarPart` height 22 + 6 below the cards' 4pt bottom margin.
    assert_eq!(r(cx, "status-bar"), [0., 872., 1440., 900.]);
    assert_eq!(r(cx, "tab-strip"), [353., 36., 1139., 68.]);
    assert_eq!(r(cx, "breadcrumbs"), [353., 68., 1139., 90.]);
    let cc = r(cx, "command-center");
    assert_eq!(cc[3] - cc[1], 24.);
    // 38vw = 547.2, snapped to whole points; measured x 472..1020.
    assert!((cc[2] - cc[0] - 547.2).abs() < 1., "{cc:?}");
    assert!((cc[0] - 472.).abs() <= 1.5, "{cc:?}");
    // The active activity item's 32pt indicator in the first 44pt row, which starts at the
    // card's top edge (measured x 10..42, y 41..73).
    assert_eq!(r(cx, "activity-files-indicator"), [10., 41., 42., 73.]);
    // The corner overlay covers the whole editor card.
    assert_eq!(r(cx, "editor-card-corners"), r(cx, "editor-card"));
    // The side bar's title area: `AREA_HEIGHT_MODERN_UI` 32 under the card's top border
    // (measured: the "···" ink at y 51..53 = 41 + 3 + 7), padding 0 4px (`.modern-ui
    // .part>.title`), actions 22pt (`.action-label{padding:3px}` around a 16px codicon).
    assert_eq!(r(cx, "sidebar-title"), [48., 36., 347., 68.]);
    assert_eq!(r(cx, "explorer-more"), [321., 41., 343., 63.]);
    // The label: the card's transparent 1px left seam border, 4px title padding and the
    // label's 8px (measured: "Explorer" ink starts at x 62).
    assert_eq!(r(cx, "sidebar-title-label")[0], 61.);
    // The secondary side bar's title follows the same `.part>.title` rule: its actions end
    // 4px inside the card's right border (measured: the close "x" ink at x 1414..1426, a
    // 16px codicon with 2px side bearings in a 22pt action).
    assert_eq!(r(cx, "aux-close"), [1409., 41., 1431., 63.]);
    assert_eq!(r(cx, "aux-maximize")[2], 1409. - layout::TOOLBAR_GAP);
}

#[gpui::test]
fn toggling_parts_reflows_the_cards(cx: &mut TestAppContext) {
    let h = setup(cx);
    let (w, hgt) = layout::REFERENCE_WINDOW;
    VisualTestContext::from_window(h.any, cx).simulate_resize(size(px(w), px(hgt)));
    cx.simulate_keystrokes(h.any, "alt-cmd-b");
    cx.run_until_parked();
    assert!(h.bounds(cx, "aux-card").is_none());
    assert_eq!(rect(h.bounds(cx, "editor-card").unwrap())[2], 1436.);
    cx.simulate_keystrokes(h.any, "cmd-b");
    cx.run_until_parked();
    // The activity bar stays; the side bar goes.
    assert_eq!(
        rect(h.bounds(cx, "left-card").unwrap()),
        [4., 35., 48., 868.]
    );
    assert_eq!(rect(h.bounds(cx, "editor-card").unwrap())[0], 52.);
    cx.simulate_keystrokes(h.any, "cmd-j");
    cx.run_until_parked();
    let panel = rect(h.bounds(cx, "panel-card").unwrap());
    assert_eq!(panel[3], 868.);
    assert_eq!(panel[1], 868. - (layout::REFERENCE_WINDOW.1 / 3.0));
    assert_eq!(rect(h.bounds(cx, "editor-card").unwrap())[3], panel[1] - 4.);
}

#[gpui::test]
fn a_window_that_becomes_visible_again_redraws(cx: &mut TestAppContext) {
    // macOS presents no frames for a window it is not showing (covered, or in Stage
    // Manager's strip), so one revealed later shows its last frame: the loading placeholder
    // of a file that loaded meanwhile. The reveal redraws it.
    let h = setup(cx);
    let renders =
        |cx: &mut TestAppContext| h.window.update(cx, |wb, _, _| wb.render_count()).unwrap();
    let vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_visibility_change(WindowVisibility::Hidden);
    vcx.run_until_parked();
    let hidden = renders(cx);
    let vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_visibility_change(WindowVisibility::Visible);
    vcx.run_until_parked();
    assert!(renders(cx) > hidden, "no frame after the reveal");
}

#[gpui::test]
fn the_shell_switches_colors_when_the_window_deactivates(cx: &mut TestAppContext) {
    let h = setup(cx);
    let active = h
        .window
        .update(cx, |wb, window, cx| wb.shell_colors(window, cx))
        .unwrap();
    assert_eq!(active.shell.to_hex(), "#191a1b");
    VisualTestContext::from_window(h.any, cx).deactivate_window();
    cx.run_until_parked();
    let inactive = h
        .window
        .update(cx, |wb, window, cx| wb.shell_colors(window, cx))
        .unwrap();
    assert_eq!(inactive.shell.to_hex(), "#121314");
    assert_eq!(inactive.title_opacity, 0.6);
}

#[gpui::test]
fn title_bar_layout_buttons_toggle_their_parts(cx: &mut TestAppContext) {
    let h = setup(cx);
    h.click(cx, "title-toggle-sidebar");
    assert!(!h.window.update(cx, |wb, _, _| wb.sidebar_visible).unwrap());
    h.click(cx, "title-toggle-panel");
    assert!(h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
    h.click(cx, "title-toggle-aux");
    assert!(!h.window.update(cx, |wb, _, _| wb.aux_visible).unwrap());
    // The command center opens the command palette.
    h.click(cx, "command-center");
    assert!(h.context_true(cx, "inQuickOpen"));
}

#[gpui::test]
fn the_explorer_without_a_folder_offers_open_folder(cx: &mut TestAppContext) {
    let h = setup(cx);
    let button = h.bounds(cx, "explorer-open-folder").expect("drawn");
    let sidebar = h.bounds(cx, "sidebar").unwrap();
    // `.welcome-view-content` has 20px side padding; the button fills the rest.
    assert_eq!(
        button.origin.x - sidebar.origin.x,
        px(layout::WELCOME_PADDING_X)
    );
    assert_eq!(button.size.height, px(layout::WELCOME_BUTTON_HEIGHT));
    h.click(cx, "explorer-open-folder");
    cx.simulate_path_prompt_response(|opts| {
        assert!(!opts.files && opts.directories);
        None
    });
}

#[gpui::test]
fn parity_regions_are_the_drawn_parts(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("main.rs", "fn main() {}\n");
    h.open(cx, &p);
    let (w, hgt) = layout::REFERENCE_WINDOW;
    VisualTestContext::from_window(h.any, cx).simulate_resize(size(px(w), px(hgt)));
    let parts = [
        ("title bar", "title-bar"),
        ("activity bar", "activity-bar"),
        ("side bar", "sidebar"),
        ("editor card", "editor-card"),
        ("editor tabs", "tab-strip"),
        ("breadcrumbs", "breadcrumbs"),
        ("editor text", "editor-text"),
        ("secondary side bar", "aux-card"),
        ("status bar", "status-bar"),
    ];
    assert_eq!(
        parts.len(),
        layout::PARITY_REGIONS.len(),
        "every region is checked"
    );
    for (name, selector) in parts {
        let [x, y, rw, rh] = layout::PARITY_REGIONS
            .iter()
            .find(|(n, _)| *n == name)
            .unwrap()
            .1;
        assert_eq!(
            rect(h.bounds(cx, selector).unwrap()),
            [x, y, x + rw, y + rh],
            "{name}"
        );
    }
}
