//! Quick Open's per-keystroke budget: ranking 100,000 files stays under a 16 ms frame.
//! Timed, so it only means something in release:
//! `cargo test --release -p nv_workspace --test quick_open_perf -- --ignored --nocapture`.
use nv_workspace::FileIndex;
use std::{
    path::Path,
    time::{Duration, Instant},
};

/// A deterministic tree shaped like a large source checkout.
fn paths(n: usize) -> Vec<String> {
    const DIRS: &[&str] = &[
        "src",
        "lib",
        "components",
        "utils",
        "test",
        "core",
        "ui",
        "widgets",
        "services",
        "models",
        "views",
        "api",
        "node_helpers",
        "common",
        "internal",
        "pkg",
        "cmd",
        "docs",
        "assets",
        "styles",
        "editor",
        "workbench",
        "browser",
        "platform",
        "contrib",
    ];
    const STEMS: &[&str] = &[
        "index",
        "main",
        "button",
        "widget",
        "editor",
        "model",
        "service",
        "helper",
        "config",
        "types",
        "view",
        "controller",
        "store",
        "reducer",
        "action",
        "layout",
        "theme",
        "icon",
        "table",
        "list",
        "tree",
        "menu",
        "dialog",
        "input",
        "search",
        "command",
        "keybinding",
    ];
    const EXTS: &[&str] = &["rs", "ts", "tsx", "js", "json", "md", "css", "test.ts"];
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = move |m: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % m as u64) as usize
    };
    (0..n)
        .map(|i| {
            let depth = 1 + next(6);
            let mut p = String::new();
            for _ in 0..depth {
                p.push_str(DIRS[next(DIRS.len())]);
                p.push('/');
            }
            let stem = STEMS[next(STEMS.len())];
            let other = STEMS[next(STEMS.len())];
            p.push_str(&format!(
                "{stem}{}{i}.{}",
                capitalize(other),
                EXTS[next(EXTS.len())]
            ));
            p
        })
        .collect()
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_ascii_uppercase().to_string() + c.as_str())
        .unwrap_or_default()
}

#[test]
#[ignore = "timed; run in release"]
fn quick_open_ranks_100k_files_within_a_frame() {
    let ix = FileIndex::from_paths(Path::new("/ws"), paths(100_000));
    let queries = [
        "w",
        "wi",
        "wid",
        "widg",
        "widge",
        "widget",
        "widgetB",
        "src/comp",
        "main.rs",
        "idx",
        "cmp btn",
        "editor/model",
        "a",
        "zzzq",
        "keybindingService",
        "\"index\"",
    ];
    let mut worst = Duration::ZERO;
    for q in queries {
        // Best of three, to leave out scheduler noise.
        let t = (0..3)
            .map(|_| {
                let t = Instant::now();
                let r = ix.search(q, &[], 512);
                std::hint::black_box(r);
                t.elapsed()
            })
            .min()
            .unwrap();
        println!("{q:>20}: {:>8.2} ms", t.as_secs_f64() * 1000.0);
        worst = worst.max(t);
    }
    println!("worst: {:.2} ms", worst.as_secs_f64() * 1000.0);
    assert!(
        worst < Duration::from_millis(16),
        "worst keystroke {worst:?}"
    );
}
