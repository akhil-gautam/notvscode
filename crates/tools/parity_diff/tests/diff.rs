use nv_parity_diff::{Image, diff_image, diff_region};

const GRAY: [u8; 4] = [0x12, 0x13, 0x14, 255];

#[test]
fn identical_images_have_no_mismatch() {
    let a = Image::new(20, 10, GRAY);
    let d = diff_region(&a, &a.clone(), "all", [0., 0., 10., 5.], 2., 0).unwrap();
    assert_eq!((d.total, d.mismatched, d.max_delta), (200, 0, 0));
}

#[test]
fn regions_are_points_scaled_to_pixels() {
    let a = Image::new(20, 10, GRAY);
    let mut b = a.clone();
    // A 2x2-point block at (1, 1) points = pixels 2..6.
    for y in 2..6 {
        for x in 2..6 {
            b.set_pixel(x, y, [0xff, 0x13, 0x14, 255]);
        }
    }
    let d = diff_region(&a, &b, "block", [0., 0., 4., 4.], 2., 8).unwrap();
    assert_eq!((d.total, d.mismatched, d.max_delta), (64, 16, 0xff - 0x12));
    let d = diff_region(&a, &b, "elsewhere", [5., 0., 5., 5.], 2., 8).unwrap();
    assert_eq!(d.mismatched, 0);
    // Regions past the edge are clipped.
    let d = diff_region(&a, &b, "clip", [8., 3., 10., 10.], 2., 8).unwrap();
    assert_eq!(d.total, 4 * 4);
}

#[test]
fn small_differences_within_tolerance_match() {
    let a = Image::new(4, 4, GRAY);
    let b = Image::new(4, 4, [0x14, 0x13, 0x14, 255]);
    let d = diff_region(&a, &b, "t", [0., 0., 4., 4.], 1., 2).unwrap();
    assert_eq!((d.mismatched, d.max_delta), (0, 2));
    let d = diff_region(&a, &b, "t", [0., 0., 4., 4.], 1., 1).unwrap();
    assert_eq!(d.mismatched, 16);
}

#[test]
fn different_sizes_are_an_error() {
    let a = Image::new(4, 4, GRAY);
    let b = Image::new(4, 5, GRAY);
    assert!(diff_region(&a, &b, "x", [0., 0., 1., 1.], 1., 0).is_err());
    assert!(diff_image(&a, &b, 0).is_err());
}

#[test]
fn png_round_trip_and_rgb_input() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = Image::new(3, 2, GRAY);
    a.set_pixel(2, 1, [1, 2, 3, 255]);
    let p = dir.path().join("a.png");
    a.save(&p).unwrap();
    assert_eq!(Image::load(&p).unwrap(), a);

    // An RGB (no alpha) PNG, as screencapture writes, loads as opaque RGBA.
    let rgb = dir.path().join("rgb.png");
    let file = std::fs::File::create(&rgb).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), 1, 1);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .unwrap()
        .write_image_data(&[9, 8, 7])
        .unwrap();
    assert_eq!(Image::load(&rgb).unwrap().pixel(0, 0), [9, 8, 7, 255]);
}

#[test]
fn the_diff_image_marks_mismatches_red() {
    let a = Image::new(2, 1, [40, 40, 40, 255]);
    let mut b = a.clone();
    b.set_pixel(1, 0, [200, 40, 40, 255]);
    let d = diff_image(&a, &b, 8).unwrap();
    assert_eq!(d.pixel(0, 0), [10, 10, 10, 255]);
    assert_eq!(d.pixel(1, 0), [255, 0, 0, 255]);
}
