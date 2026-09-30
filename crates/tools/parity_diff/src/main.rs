//! `parity_diff <reference.png> <actual.png> [--out diff.png] [--tolerance N] [--max-ratio R]`
//!
//!   `[--max-edge-ratio E]`
//!
//! Prints one line per region of `nv_shell::layout::PARITY_REGIONS` and exits 1 when any
//! region's mismatching fraction exceeds `--max-ratio`, or any 2pt band along one of its
//! edges exceeds `--max-edge-ratio` (defaults in [`Thresholds`]). Scale is inferred from the
//! image width against the 1440pt reference window.
use anyhow::{Context as _, Result, bail};
use nv_parity_diff::{Image, Thresholds, compare, diff_image};
use nv_shell::layout::{PARITY_REGIONS, REFERENCE_WINDOW};
use std::path::PathBuf;

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mut files = Vec::new();
    let mut out = None;
    let mut t = Thresholds::default();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--out" => out = Some(PathBuf::from(args.next().context("--out needs a path")?)),
            "--tolerance" => t.tolerance = args.next().context("--tolerance needs N")?.parse()?,
            "--max-ratio" => t.max_ratio = args.next().context("--max-ratio needs R")?.parse()?,
            "--max-edge-ratio" => {
                t.max_edge_ratio = args.next().context("--max-edge-ratio needs E")?.parse()?
            }
            _ => files.push(PathBuf::from(a)),
        }
    }
    let [reference, actual] = files.as_slice() else {
        bail!(
            "usage: parity_diff <reference.png> <actual.png> [--out diff.png] [--tolerance N] [--max-ratio R] [--max-edge-ratio E]"
        );
    };
    let (reference, actual) = (Image::load(reference)?, Image::load(actual)?);
    let scale = reference.width as f32 / REFERENCE_WINDOW.0;
    let reports = compare(&reference, &actual, &PARITY_REGIONS, scale, t)?;
    println!(
        "{:<26} {:>9} {:>7} {:>5}",
        "region", "mismatch", "ratio", "max"
    );
    for r in &reports {
        for (d, limit) in std::iter::once((&r.whole, t.max_ratio))
            .chain(r.edges.iter().map(|e| (e, t.max_edge_ratio)))
        {
            println!(
                "{:<26} {:>9} {:>6.2}% {:>5}{}",
                d.name,
                d.mismatched,
                d.ratio() * 100.,
                d.max_delta,
                if d.ratio() > limit { "  FAIL" } else { "" }
            );
        }
    }
    if let Some(out) = out {
        diff_image(&reference, &actual, t.tolerance)?.save(&out)?;
        println!("diff image: {}", out.display());
    }
    if reports.iter().any(|r| r.failed) {
        std::process::exit(1);
    }
    Ok(())
}
