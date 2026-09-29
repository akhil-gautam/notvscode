//! Spec §1 rule: no crate under crates/core may depend on gpui.
use std::{fs, path::PathBuf};

#[test]
fn core_crates_do_not_depend_on_gpui() {
    let core_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut offenders = Vec::new();
    for entry in fs::read_dir(&core_dir).unwrap() {
        let manifest = entry.unwrap().path().join("Cargo.toml");
        let Ok(text) = fs::read_to_string(&manifest) else {
            continue;
        };
        for line in text.lines() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("gpui") {
                offenders.push(format!("{}: {}", manifest.display(), line));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "core crates depend on gpui:\n{}",
        offenders.join("\n")
    );
}
