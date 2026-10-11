//! The minimap's geometry against numbers computed with a line-by-line port of VS Code's
//! `_computeMinimapLayout`, `computeContainedMinimapLineCount` and `MinimapLayout.create`.
use nv_editor_view::minimap::{
    GeometryInput, MinimapOptions, MinimapRender, MinimapSide, MinimapSize, StableFit,
    compute_geometry, contained_line_count, sampled_lines,
};

fn input() -> GeometryInput {
    GeometryInput {
        outer_width: 800.0,
        outer_height: 540.0,
        line_height: 18.0,
        typical_char_width: 7.2,
        vertical_scrollbar_width: 14.0,
        view_line_count: 50,
        remaining_width: 740.0,
        is_viewport_wrapping: false,
    }
}

fn geo(opts: MinimapOptions, input: GeometryInput) -> nv_editor_view::minimap::MinimapGeometry {
    compute_geometry(&opts, &input, StableFit::default())
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
fn the_default_options_give_the_layout_the_minimap_already_had() {
    let g = geo(MinimapOptions::default(), input());
    assert_eq!(g.render, MinimapRender::Characters);
    assert_eq!(g.left, 690.0);
    assert_eq!(g.width, 96.0);
    assert_eq!(g.scale, 1);
    assert_eq!(g.device_line_height, 2);
    assert_eq!(g.row_pitch, 2.0);
    assert_eq!(g.char_width, 1.0);
    assert_eq!(g.gutter, 8.0);
    assert_eq!(g.canvas_height, 540);
    assert_eq!(g.text_offset, 0.0);
    assert_eq!(g.text_height, 2.0);
    assert!(!g.height_is_editor_height);
    assert!(!g.sampling);
}

#[test]
fn at_pixel_ratio_two_the_cells_keep_their_css_size_and_the_gutter_halves() {
    let g = geo(
        MinimapOptions {
            pixel_ratio: 2.0,
            ..MinimapOptions::default()
        },
        input(),
    );
    assert_eq!(g.scale, 2);
    assert_eq!(g.device_line_height, 4);
    assert_eq!(g.row_pitch, 2.0);
    assert_eq!(g.char_width, 1.0);
    assert_eq!(g.gutter, 4.0);
    assert_eq!(g.width, 96.0);
    assert_eq!(g.canvas_height, 1080);
}

#[test]
fn a_fractional_ratio_keeps_the_scale_and_shrinks_the_cells() {
    let g = geo(
        MinimapOptions {
            pixel_ratio: 1.5,
            ..MinimapOptions::default()
        },
        input(),
    );
    assert_eq!(g.scale, 1);
    assert_eq!(g.device_line_height, 2);
    assert_eq!(g.width, 69.0);
    assert_eq!(g.left, 717.0);
    assert_eq!(g.canvas_height, 810);
    assert!(close(g.row_pitch, 1.3333), "{}", g.row_pitch);
    assert!(close(g.char_width, 0.6667), "{}", g.char_width);
    assert!(close(g.gutter, 5.3333), "{}", g.gutter);
}

#[test]
fn scale_two_and_three_double_and_triple_the_cells() {
    let two = geo(
        MinimapOptions {
            scale: 2,
            ..MinimapOptions::default()
        },
        input(),
    );
    assert_eq!((two.width, two.left), (165.0, 621.0));
    assert_eq!((two.device_line_height, two.row_pitch), (4, 4.0));
    assert_eq!((two.char_width, two.gutter), (2.0, 8.0));
    let three = geo(
        MinimapOptions {
            scale: 3,
            ..MinimapOptions::default()
        },
        input(),
    );
    assert_eq!((three.width, three.left), (220.0, 566.0));
    assert_eq!((three.device_line_height, three.row_pitch), (6, 6.0));
    assert_eq!(three.char_width, 3.0);
}

#[test]
fn render_characters_off_draws_blocks_in_three_pixel_rows() {
    let g = geo(
        MinimapOptions {
            render_characters: false,
            ..MinimapOptions::default()
        },
        input(),
    );
    assert_eq!(g.render, MinimapRender::Blocks);
    assert_eq!(g.device_line_height, 3);
    assert_eq!(g.row_pitch, 3.0);
    assert_eq!(g.text_height, 2.0);
    assert_eq!(g.text_offset, 0.0);
    assert_eq!(g.width, 96.0);
}

#[test]
fn max_column_counts_minimap_chars_not_pixels() {
    let g = geo(MinimapOptions::default().with_max_column(40), input());
    assert_eq!((g.width, g.left), (40.0, 746.0));
    let g = geo(
        MinimapOptions {
            scale: 2,
            ..MinimapOptions::default()
        }
        .with_max_column(40),
        input(),
    );
    assert_eq!((g.width, g.left), (80.0, 706.0));
}

#[test]
fn the_left_side_puts_the_minimap_at_zero() {
    let g = geo(
        MinimapOptions {
            side: MinimapSide::Left,
            ..MinimapOptions::default()
        },
        input(),
    );
    assert_eq!((g.left, g.width), (0.0, 96.0));
}

fn sized(size: MinimapSize) -> MinimapOptions {
    MinimapOptions {
        size,
        ..MinimapOptions::default()
    }
}

#[test]
fn fill_stretches_the_minimap_over_the_editor_height() {
    let g = geo(sized(MinimapSize::Fill), input());
    assert!(g.height_is_editor_height);
    assert!(!g.sampling);
    assert_eq!(g.scale, 2);
    assert_eq!(g.device_line_height, 6);
    assert_eq!(g.canvas_height, 474);
    assert!(close(g.row_pitch, 6.8354), "{}", g.row_pitch);
    assert_eq!(g.char_width, 1.0);
    assert_eq!(g.gutter, 4.0);
    // floor((6 - 4) / 2) = 1 and 2 * 2 device pixels, both times 6.8354 / 6.
    assert!(close(g.text_offset, 1.1392), "{}", g.text_offset);
    assert!(close(g.text_height, 4.5570), "{}", g.text_height);
    let long = geo(
        sized(MinimapSize::Fill),
        GeometryInput {
            view_line_count: 500,
            ..input()
        },
    );
    assert_eq!(long.scale, 1);
    assert_eq!(long.device_line_height, 1);
    assert_eq!(long.canvas_height, 529);
    assert!(close(long.row_pitch, 1.0208), "{}", long.row_pitch);
}

#[test]
fn fit_leaves_a_short_document_alone_and_shrinks_a_long_one() {
    let short = geo(
        sized(MinimapSize::Fit),
        GeometryInput {
            view_line_count: 10,
            ..input()
        },
    );
    assert!(!short.height_is_editor_height);
    assert_eq!(short.row_pitch, 2.0);
    let long = geo(
        sized(MinimapSize::Fit),
        GeometryInput {
            view_line_count: 300,
            ..input()
        },
    );
    assert!(long.height_is_editor_height);
    assert_eq!(long.scale, 1);
    assert_eq!(long.device_line_height, 1);
    assert_eq!(long.canvas_height, 329);
    assert!(close(long.row_pitch, 1.6413), "{}", long.row_pitch);
}

#[test]
fn contained_line_count_matches_the_bundle() {
    let c = contained_line_count(1000, 540.0, 18.0, 1.0);
    assert_eq!(c.typical_viewport_lines, 30.0);
    assert_eq!(c.extra_before, 0);
    // A fraction in general (`e - 1`); a whole number here.
    assert_eq!(c.extra_beyond, 29.0);
    assert!(close(c.desired_ratio, 1.9056), "{}", c.desired_ratio);
    assert_eq!(c.minimap_line_count, 524);
}

#[test]
fn a_document_longer_than_the_minimap_is_sampled() {
    let g = geo(
        sized(MinimapSize::Fit),
        GeometryInput {
            view_line_count: 1000,
            ..input()
        },
    );
    assert!(g.sampling);
    assert!(g.height_is_editor_height);
    assert_eq!(g.scale, 1);
    assert_eq!(g.device_line_height, 1);
    assert_eq!(g.canvas_height, 540);
    assert_eq!(g.row_pitch, 1.0);
    let lines = sampled_lines(1000, 524);
    assert_eq!(lines.len(), 524);
    assert_eq!(lines[..5], [1, 3, 5, 7, 9]);
    assert_eq!(lines[521..], [995, 997, 1000]);
    assert!(sampled_lines(50, 341).is_empty());
}

#[test]
fn a_change_of_show_slider_resets_the_stable_fit() {
    // The bundle's `stableMinimapLayoutInput` comparison includes `showSlider`.
    let wrapping = GeometryInput {
        is_viewport_wrapping: true,
        view_line_count: 300,
        ..input()
    };
    let opts = sized(MinimapSize::Fit);
    let stable = compute_geometry(&opts, &wrapping, StableFit::default()).stable;
    let short = GeometryInput {
        view_line_count: 10,
        remaining_width: 700.0,
        ..wrapping
    };
    assert!(compute_geometry(&opts, &short, stable).height_is_editor_height);
    let always = MinimapOptions {
        show_slider_always: true,
        ..opts
    };
    assert!(!compute_geometry(&always, &short, stable).height_is_editor_height);
}

#[test]
fn fit_stays_stretched_while_wrapping_changes_the_line_count() {
    let wrapping = GeometryInput {
        is_viewport_wrapping: true,
        view_line_count: 300,
        ..input()
    };
    let opts = sized(MinimapSize::Fit);
    let first = compute_geometry(&opts, &wrapping, StableFit::default());
    assert!(first.height_is_editor_height);
    let stable = first.stable;
    let short = GeometryInput {
        view_line_count: 10,
        remaining_width: 700.0,
        ..wrapping
    };
    // The remaining width did not grow: still stretched, from what the first call left.
    let kept = compute_geometry(&opts, &short, stable);
    assert!(kept.height_is_editor_height);
    // Without that state, 10 lines are not stretched.
    assert!(!compute_geometry(&opts, &short, StableFit::default()).height_is_editor_height);
    // It grew: not stable any more.
    let grown = GeometryInput {
        remaining_width: 760.0,
        ..short
    };
    assert!(!compute_geometry(&opts, &grown, stable).height_is_editor_height);
    // Not wrapping: not stable.
    let plain = GeometryInput {
        is_viewport_wrapping: false,
        ..short
    };
    assert!(!compute_geometry(&opts, &plain, stable).height_is_editor_height);
}
