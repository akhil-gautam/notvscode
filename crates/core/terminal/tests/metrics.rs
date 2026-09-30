use nv_terminal::metrics::{CellGeometry, FontMetrics, content_size, grid_size};

/// Menlo 12: advance 0.6021 em, ascent + descent 1.1641 em.
const MENLO_12: FontMetrics = FontMetrics {
    char_width: 7.224_609_4,
    char_height: 13.968_75,
};

#[test]
fn menlo_12_on_a_retina_screen_is_7_by_14() {
    let g = CellGeometry::new(MENLO_12, 2.0, 1.0, 0.0);
    assert_eq!((g.char_width, g.char_height), (14, 28));
    assert_eq!((g.cell_width, g.cell_height), (14, 28));
    assert_eq!((g.cell_width_pt(), g.cell_height_pt()), (7.0, 14.0));
    assert_eq!((g.char_top, g.char_left), (0, 0));
}

#[test]
fn line_height_and_letter_spacing() {
    let g = CellGeometry::new(MENLO_12, 2.0, 1.2, 2.0);
    assert_eq!(g.cell_height, 33, "floor(28 * 1.2)");
    assert_eq!(g.char_top, 3, "round((33 - 28) / 2)");
    assert_eq!(g.cell_width, 16);
    assert_eq!(g.char_left, 1);
    let g = CellGeometry::new(MENLO_12, 1.0, 1.0, 0.0);
    assert_eq!((g.cell_width, g.cell_height), (7, 14));
}

#[test]
fn nonsense_inputs_give_a_usable_cell() {
    let g = CellGeometry::new(MENLO_12, f32::NAN, f32::INFINITY, 0.0);
    assert!(g.cell_width >= 1 && g.cell_height >= 1);
    let tiny = FontMetrics {
        char_width: 0.0,
        char_height: 0.0,
    };
    for spacing in [f32::INFINITY, f32::NAN, 1e30] {
        let g = CellGeometry::new(MENLO_12, 2.0, 1.0, spacing);
        assert!(g.cell_width <= 2014, "{spacing}: {}", g.cell_width);
        assert!(g.char_left <= 1000, "{spacing}: {}", g.char_left);
    }
    let g = CellGeometry::new(tiny, 2.0, 1.0, -5.0);
    assert_eq!((g.cell_width, g.cell_height), (1, 1));
    assert_eq!(grid_size(tiny, 2.0, 1.0, 0.0, 800.0, 200.0).0, 1);
}

#[test]
fn grid_size_uses_unrounded_width_and_rounded_rows() {
    // cols = floor(1600 / 14.449), rows = floor(368 / 28)
    assert_eq!(grid_size(MENLO_12, 2.0, 1.0, 0.0, 800.0, 184.0), (110, 13));
    assert_eq!(grid_size(MENLO_12, 2.0, 1.0, 0.0, 0.0, 0.0), (1, 1));
}

#[test]
fn padding_and_scrollbar_come_off_the_pane() {
    assert_eq!(content_size(830.0, 200.0), (800.0, 184.0));
    assert_eq!(content_size(10.0, 5.0), (0.0, 0.0));
    assert_eq!(content_size(9000.0, 100.0).0, 4096.0);
}
