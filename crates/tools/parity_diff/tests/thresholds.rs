//! The default thresholds against VS Code's regions: they must catch Dark 2026's 7-step
//! surface differences and a 1pt border on any region, and the binary must fail loudly.
use nv_parity_diff::{Image, Thresholds, compare, diff_region};
use nv_shell::layout::{PARITY_REGIONS, REFERENCE_WINDOW};
use std::process::Command;

const SHELL: [u8; 4] = [0x12, 0x13, 0x14, 255];
const CARD: [u8; 4] = [0x19, 0x1a, 0x1b, 255];

fn window(fill: [u8; 4]) -> Image {
    let (w, h) = REFERENCE_WINDOW;
    Image::new(w as u32, h as u32, fill)
}

fn region(name: &str) -> [f32; 4] {
    PARITY_REGIONS.iter().find(|(n, _)| *n == name).unwrap().1
}

fn failed(reference: &Image, actual: &Image) -> Vec<String> {
    compare(
        reference,
        actual,
        &PARITY_REGIONS,
        1.,
        Thresholds::default(),
    )
    .unwrap()
    .into_iter()
    .filter(|r| r.failed)
    .map(|r| r.whole.name)
    .collect()
}

#[test]
fn a_seven_step_difference_mismatches_at_the_default_tolerance() {
    let a = Image::new(4, 4, SHELL);
    let b = Image::new(4, 4, CARD);
    let d = diff_region(
        &a,
        &b,
        "t",
        [0., 0., 4., 4.],
        1.,
        Thresholds::default().tolerance,
    )
    .unwrap();
    assert_eq!((d.mismatched, d.max_delta), (16, 7));
}

#[test]
fn the_active_shell_colour_fails_the_status_bar() {
    let reference = window(SHELL);
    let mut actual = reference.clone();
    let [x, y, w, h] = region("status bar");
    for py in y as u32..(y + h) as u32 {
        for px in x as u32..(x + w) as u32 {
            actual.set_pixel(px, py, CARD);
        }
    }
    assert_eq!(failed(&reference, &reference), Vec::<String>::new());
    assert!(failed(&reference, &actual).contains(&"status bar".to_string()));
}

#[test]
fn a_one_point_border_fails_every_region() {
    let reference = window(SHELL);
    for (name, [x, y, w, h]) in PARITY_REGIONS {
        // A 1pt line along the region's right edge only: well under 2% of the large
        // regions, so only the edge band catches it.
        let mut actual = reference.clone();
        let px = (x + w) as u32 - 1;
        for py in y as u32..(y + h) as u32 {
            actual.set_pixel(px, py, [0x2a, 0x2b, 0x2c, 255]);
        }
        let report = compare(
            &reference,
            &actual,
            &PARITY_REGIONS,
            1.,
            Thresholds::default(),
        )
        .unwrap()
        .into_iter()
        .find(|r| r.whole.name == name)
        .unwrap();
        assert!(report.failed, "{name}: {report:?}");
    }
}

#[test]
fn an_empty_region_is_an_error() {
    let a = window(SHELL);
    assert!(diff_region(&a, &a, "empty", [10., 10., 0., 5.], 1., 2).is_err());
    assert!(diff_region(&a, &a, "outside", [2000., 10., 5., 5.], 1., 2).is_err());
}

fn run(reference: &std::path::Path, actual: &std::path::Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_parity_diff"))
        .arg(reference)
        .arg(actual)
        .output()
        .unwrap()
}

#[test]
fn the_binary_exits_1_on_a_mismatch_and_on_a_missing_file() {
    let dir = tempfile::tempdir().unwrap();
    let (r, same, other) = (
        dir.path().join("r.png"),
        dir.path().join("same.png"),
        dir.path().join("other.png"),
    );
    window(SHELL).save(&r).unwrap();
    window(SHELL).save(&same).unwrap();
    window(CARD).save(&other).unwrap();

    let ok = run(&r, &same);
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stdout)
    );
    let bad = run(&r, &other);
    assert_eq!(bad.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&bad.stdout).contains("FAIL"));
    let missing = run(&r, &dir.path().join("nope.png"));
    assert_eq!(missing.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("nope.png"));
    let usage = Command::new(env!("CARGO_BIN_EXE_parity_diff"))
        .output()
        .unwrap();
    assert_eq!(usage.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&usage.stderr).contains("usage"));
}
