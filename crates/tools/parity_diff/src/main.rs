//! `parity_diff <reference.png> <actual.png> [--out diff.png] [--tolerance N] [--max-ratio R]`
//!
//! Prints one line per region of `nv_shell::layout::PARITY_REGIONS` and exits 1 when any
//! region's mismatching fraction exceeds `--max-ratio` (default 0.02). Scale is inferred
//! from the image width against the 1440pt reference window.
use anyhow::{Context as _, Result, bail};
use nv_parity_diff::{Image, diff_image, diff_region};
use nv_shell::layout::{PARITY_REGIONS, REFERENCE_WINDOW};
use std::path::PathBuf;

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mut files = Vec::new();
    let (mut out, mut tolerance, mut max_ratio) = (None, 8u8, 0.02f64);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--out" => out = Some(PathBuf::from(args.next().context("--out needs a path")?)),
            "--tolerance" => tolerance = args.next().context("--tolerance needs N")?.parse()?,
            "--max-ratio" => max_ratio = args.next().context("--max-ratio needs R")?.parse()?,
            _ => files.push(PathBuf::from(a)),
        }
    }
    let [reference, actual] = files.as_slice() else {
        bail!(
            "usage: parity_diff <reference.png> <actual.png> [--out diff.png] [--tolerance N] [--max-ratio R]"
        );
    };
    let (reference, actual) = (Image::load(reference)?, Image::load(actual)?);
    let scale = reference.width as f32 / REFERENCE_WINDOW.0;
    let mut failed = false;
    println!(
        "{:<20} {:>9} {:>7} {:>5}",
        "region", "mismatch", "ratio", "max"
    );
    for (name, region) in PARITY_REGIONS {
        let d = diff_region(&reference, &actual, name, region, scale, tolerance)?;
        let bad = d.ratio() > max_ratio;
        failed |= bad;
        println!(
            "{:<20} {:>9} {:>6.2}% {:>5}{}",
            d.name,
            d.mismatched,
            d.ratio() * 100.,
            d.max_delta,
            if bad { "  FAIL" } else { "" }
        );
    }
    if let Some(out) = out {
        diff_image(&reference, &actual, tolerance)?.save(&out)?;
        println!("diff image: {}", out.display());
    }
    if failed {
        std::process::exit(1);
    }
    Ok(())
}
