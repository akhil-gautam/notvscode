use nv_shell::layout::PanelPosition::Bottom;
use nv_shell::part_sizes::{DragOutcome::*, Part::*, *};

#[test]
fn defaults_follow_min_of_the_constant_and_a_quarter_of_the_window() {
    let d = PartSizes::defaults((1440.0, 900.0));
    assert_eq!((d.sidebar, d.aux, d.panel), (300.0, 292.0, 300.0));
    let d = PartSizes::defaults((800.0, 600.0));
    assert_eq!(
        (d.sidebar, d.aux),
        (200.0, 200.0),
        "W/4 under the constants"
    );
    // The panel's default is a third of the window height (bundle `height / 3`), never a
    // fixed number.
    assert_eq!(d.panel, 200.0);
    assert_eq!(PartSizes::defaults((1440.0, 900.0)).panel, 300.0);
    assert_eq!(PartSizes::defaults((1200.0, 800.0)).panel, 800.0 / 3.0);
    assert_eq!(PartSizes::default_of(Panel, (1000.0, 1200.0)), 400.0);
}

#[test]
fn dragging_the_side_bar_under_half_its_minimum_hides_it() {
    // 1000 shared by the side bar and the editor beside it.
    let drag = |target: f32, visible| {
        PartSizes::drag(SideBar, Bottom, 1000.0, 300.0, target - 300.0, visible)
    };
    assert_eq!(drag(170.0, true), Size(170.0));
    assert_eq!(
        drag(100.0, true),
        Size(170.0),
        "between half and the minimum it stays at the minimum"
    );
    assert_eq!(drag(86.0, true), Size(170.0));
    assert_eq!(
        drag(84.0, true),
        Hide,
        "under 170 - floor(170/2) = 85 it snaps shut"
    );
    assert_eq!(drag(-40.0, true), Hide);
}

#[test]
fn a_hidden_side_bar_reappears_when_dragged_past_half_its_minimum() {
    let drag = |target: f32| PartSizes::drag(SideBar, Bottom, 1000.0, 0.0, target, false);
    assert_eq!(drag(84.0), Keep);
    assert_eq!(drag(86.0), Size(170.0));
    assert_eq!(drag(400.0), Size(400.0));
}

#[test]
fn a_part_cannot_take_the_editors_minimum() {
    let (min, max) = PartSizes::limits(SideBar, Bottom, 600.0);
    assert_eq!((min, max), (170.0, 600.0 - EDITOR_MIN_WIDTH));
    assert_eq!(
        PartSizes::drag(SideBar, Bottom, 600.0, 300.0, 900.0, true),
        Size(380.0)
    );
}

#[test]
fn the_panel_never_shrinks_the_editor_below_its_minimum_height() {
    let (min, max) = PartSizes::limits(Panel, Bottom, 500.0);
    assert_eq!((min, max), (PANEL_MIN_HEIGHT, 500.0 - EDITOR_MIN_HEIGHT));
}

const BOTH: Shown = Shown {
    sidebar: true,
    aux: true,
    panel: false,
};

/// VS Code's split view only clamps each view to its minimum when the window shrinks: it never
/// hides a part (`distributeEmptySpace` clamps to `minimumSize`).
#[test]
fn a_narrow_window_shrinks_the_side_bars_toward_their_minimums() {
    let mut s = PartSizes {
        sidebar: 300.0,
        aux: 300.0,
        panel: 200.0,
        panel_width: 300.0,
    };
    // Room for the editor's minimum and 500 of side bars: 100 too much, shared by slack.
    s.fit_row(EDITOR_MIN_WIDTH + 500.0, BOTH);
    assert_eq!((s.sidebar, s.aux), (250.0, 250.0));
    // Unequal slack gives up in proportion to it.
    let mut s = PartSizes {
        sidebar: 270.0,
        aux: 170.0,
        panel: 200.0,
        panel_width: 300.0,
    };
    s.fit_row(EDITOR_MIN_WIDTH + 340.0, BOTH);
    assert_eq!((s.sidebar, s.aux), (170.0, 170.0));
    let mut s = PartSizes {
        sidebar: 370.0,
        aux: 270.0,
        panel: 200.0,
        panel_width: 300.0,
    };
    s.fit_row(EDITOR_MIN_WIDTH + 500.0, BOTH);
    assert_eq!(
        (s.sidebar, s.aux),
        (370.0 - 140.0 * 200.0 / 300.0, 270.0 - 140.0 * 100.0 / 300.0)
    );
}

#[test]
fn a_window_too_small_for_the_minimums_keeps_them_and_hides_nothing() {
    let mut s = PartSizes::defaults((1440.0, 900.0));
    s.fit_row(300.0, BOTH);
    assert_eq!((s.sidebar, s.aux), (SIDEBAR_MIN, AUX_BAR_MIN));
}

#[test]
fn a_part_that_is_not_shown_is_left_alone_when_the_window_narrows() {
    let mut s = PartSizes {
        sidebar: 300.0,
        aux: 300.0,
        panel: 200.0,
        panel_width: 300.0,
    };
    s.fit_row(
        EDITOR_MIN_WIDTH + 200.0,
        Shown {
            sidebar: true,
            aux: false,
            panel: false,
        },
    );
    assert_eq!((s.sidebar, s.aux), (200.0, 300.0));
}

#[test]
fn the_panel_fits_its_column_between_its_limits() {
    let shown = Shown {
        sidebar: false,
        aux: false,
        panel: true,
    };
    let mut s = PartSizes::defaults((1440.0, 900.0));
    s.panel = 2000.0;
    s.fit_column(600.0, shown, Bottom);
    assert_eq!(s.panel, 600.0 - EDITOR_MIN_HEIGHT);
    s.panel = 5.0;
    s.fit_column(600.0, shown, Bottom);
    assert_eq!(s.panel, PANEL_MIN_HEIGHT);
    // Not shown: untouched.
    s.panel = 2000.0;
    s.fit_column(
        600.0,
        Shown {
            panel: false,
            ..shown
        },
        Bottom,
    );
    assert_eq!(s.panel, 2000.0);
}

#[test]
fn fit_never_produces_a_negative_or_nan_size() {
    for w in [0.0, 1.0, f32::NAN, -5.0] {
        let mut s = PartSizes::defaults((1440.0, 900.0));
        s.fit_row(
            w,
            Shown {
                sidebar: true,
                aux: true,
                panel: true,
            },
        );
        assert!(s.sidebar.is_finite() && s.sidebar >= 0.0 && s.aux.is_finite() && s.aux >= 0.0);
    }
}

#[test]
fn sizes_round_trip_through_json_and_a_wrong_type_is_refused() {
    let s = PartSizes {
        sidebar: 311.0,
        aux: 222.0,
        panel: 150.0,
        panel_width: 300.0,
    };
    assert_eq!(PartSizes::from_json(&s.to_json()), Some(s));
    assert_eq!(
        PartSizes::from_json(&serde_json::json!({"sidebar": "wide"})),
        None
    );
}

const SIDE_BY_SIDE: Shown = Shown {
    sidebar: true,
    aux: true,
    panel: true,
};

#[test]
fn the_vertical_panel_default_is_a_quarter_of_the_window_width() {
    assert_eq!(PartSizes::defaults((1440.0, 900.0)).panel_width, 360.0);
    assert_eq!(PartSizes::defaults((800.0, 600.0)).panel_width, 200.0);
}

#[test]
fn a_vertical_panel_takes_its_300_pixels_out_of_the_row() {
    use nv_shell::layout::PanelPosition::{Left, Right};
    for pos in [Left, Right] {
        // Roomy: nothing hides, the editor keeps its minimum by shrinking the side bars.
        let mut s = PartSizes::defaults((1440.0, 900.0));
        let drawn = s.fit_row_pos(900.0, SIDE_BY_SIDE, pos);
        assert_eq!(drawn, SIDE_BY_SIDE, "the minimums (864) fit in 900");
        let editor = 900.0 - s.sidebar - s.aux - s.panel_width - 4.0;
        assert!(editor >= EDITOR_MIN_WIDTH - 0.01, "{editor}");
        assert!(s.panel_width >= 300.0);
        // Too narrow for the minimums: the secondary side bar goes first.
        let mut s = PartSizes::defaults((1440.0, 900.0));
        let drawn = s.fit_row_pos(700.0, SIDE_BY_SIDE, pos);
        assert_eq!((drawn.sidebar, drawn.aux, drawn.panel), (true, false, true));
        // The hidden secondary side bar gives its gap (4) back to the row.
        let editor = 704.0 - s.sidebar - s.panel_width - 4.0;
        assert!(editor >= EDITOR_MIN_WIDTH - 0.01, "{editor}");
        // Narrower still: the side bar goes too; the panel and the editor never do.
        let mut s = PartSizes::defaults((1440.0, 900.0));
        let drawn = s.fit_row_pos(540.0, SIDE_BY_SIDE, pos);
        assert_eq!(
            (drawn.sidebar, drawn.aux, drawn.panel),
            (false, false, true)
        );
        assert!(s.panel_width >= 300.0);
        // A row below even the panel and the editor: the panel keeps its minimum.
        let mut s = PartSizes::defaults((1440.0, 900.0));
        let drawn = s.fit_row_pos(300.0, SIDE_BY_SIDE, pos);
        assert!(drawn.panel);
        assert_eq!(s.panel_width, 300.0);
    }
    // A panel below the editor changes none of this.
    let mut s = PartSizes::defaults((1440.0, 900.0));
    let drawn = s.fit_row_pos(300.0, SIDE_BY_SIDE, Bottom);
    assert_eq!(drawn, SIDE_BY_SIDE);
}

#[test]
fn from_json_without_panel_width_takes_the_default() {
    let s =
        PartSizes::from_json(&serde_json::json!({"sidebar": 300.0, "aux": 292.0, "panel": 200.0}))
            .unwrap();
    assert_eq!(
        s.panel_width,
        PartSizes::defaults((1440.0, 900.0)).panel_width
    );
    let kept = PartSizes {
        panel_width: 411.0,
        ..s
    };
    assert_eq!(PartSizes::from_json(&kept.to_json()), Some(kept));
    assert_eq!(
        PartSizes::from_json(
            &serde_json::json!({"sidebar": 1.0, "aux": 1.0, "panel": 1.0, "panel_width": "x"})
        ),
        None
    );
}
