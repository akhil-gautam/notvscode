//! No test starts the user's real agent CLIs (P7-SAFE-1). The fuse (`NV_TEST_NO_REAL_AGENTS`)
//! refuses them at run time; this reads every test source under `crates/` and fails on a
//! pattern that reaches the machine's own lookup: it is caught in review, not on a machine
//! that has an agent installed. `agent_host/tests/live.rs` (ignored, `NV_LIVE_AGENTS=1`) is
//! the one file allowed to.
use std::path::{Path, PathBuf};

/// Patterns that reach the default lookup or the real launcher.
const FORBIDDEN: &[&str] = &[
    "AgentHostGlobal::installed",
    "agents: None",
    "Agents::detect(",
    "SearchPath::detect(",
    "Detection::default()",
];

/// A call to this needs a `set_detection` in the same file (the test's own, fake lookup).
const NEEDS_SET_DETECTION: &str = "detect_agents(";

/// The files allowed to use the real agents.
const ALLOWED: &[&str] = &["agent_host/tests/live.rs"];

/// What in `text` (a test source) starts or may start a real agent. Comments are skipped.
fn violations(text: &str) -> Vec<String> {
    let code: Vec<&str> = text
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect();
    let joined = code.join("\n");
    let mut out: Vec<String> = FORBIDDEN
        .iter()
        .filter(|p| joined.contains(**p))
        .map(|p| format!("`{p}`"))
        .collect();
    if joined.contains(NEEDS_SET_DETECTION) && !joined.contains("set_detection") {
        out.push(format!("`{NEEDS_SET_DETECTION}` without `set_detection`"));
    }
    out
}

fn test_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            test_sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn no_test_source_reaches_the_real_agents() {
    // crates/core/agents -> crates
    let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates dir")
        .to_path_buf();
    let mut files = Vec::new();
    for group in std::fs::read_dir(&crates).unwrap().flatten() {
        for krate in std::fs::read_dir(group.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            test_sources(&krate.path().join("tests"), &mut files);
        }
    }
    assert!(files.len() > 100, "found only {} test files", files.len());
    let mut bad = Vec::new();
    for f in files {
        let rel = f.strip_prefix(&crates).unwrap_or(&f);
        let rel_s = rel.to_string_lossy();
        // This file names the patterns.
        if rel_s.ends_with("agents/tests/guard.rs") || ALLOWED.iter().any(|a| rel_s.ends_with(a)) {
            continue;
        }
        let text = std::fs::read_to_string(&f).unwrap_or_default();
        for v in violations(&text) {
            bad.push(format!("{rel_s}: {v}"));
        }
    }
    assert!(
        bad.is_empty(),
        "tests that may run a real agent:\n{}",
        bad.join("\n")
    );
}

#[test]
fn a_planted_pattern_is_caught() {
    for planted in [
        "let g = AgentHostGlobal::installed();",
        "AgentHostGlobal { launcher, agents: None, cwd }",
        "let a = Agents::detect();",
        "let s = SearchPath::detect(Duration::from_secs(1));",
        "p.detect_agents(cx);",
        "let d = Detection::default();",
    ] {
        assert!(!violations(planted).is_empty(), "{planted}");
    }
}

#[test]
fn a_detection_with_its_own_lookup_and_a_comment_are_not_flagged() {
    assert!(violations("p.set_detection(d);\np.detect_agents(cx);").is_empty());
    assert!(violations("// Agents::detect( is what the app does\nlet x = 1;").is_empty());
    assert!(violations("d.installed()").is_empty());
}
