//! No test starts the user's real agent CLIs (P7-SAFE-1). The fuse (`NV_TEST_NO_REAL_AGENTS`)
//! refuses them at run time; this reads every test source under `crates/` and fails on a
//! pattern that reaches the machine's own lookup: it is caught in review, not on a machine
//! that has an agent installed. `agent_host/tests/live.rs` (ignored, `NV_LIVE_AGENTS=1`) is
//! the one file allowed to.
use std::path::{Path, PathBuf};

/// Patterns that reach the default lookup or the real launcher (test sources only).
const FORBIDDEN: &[&str] = &[
    "AgentHostGlobal::installed",
    "agents: None",
    "Agents::detect(",
    "SearchPath::detect(",
    "SearchPath::detect_with(",
    "Detection::default()",
];

/// Forbidden unless the same file has a `set_detection` or an injected probe: they take a
/// lookup in the caller's hands, which a test must give.
const NEEDS_OWN_LOOKUP: &[&str] = &[
    "detect_agents(",
    "Agents::detect_with(",
    "Agents::detect_after_capture(",
];

/// The fuse's off switch, in `src` and tests: it disarms the fuse for the whole process.
const LIFT: &[&str] = &["allow_real_agents_for_live_tests", "lift_for_live_tests"];

/// A pattern that is fine in one named file (by path under `crates/`, component-wise).
/// `SearchPath::detect_from(` only builds a search path from a script's shell and resolves
/// nothing.
const FILE_ALLOWED: &[(&str, &str)] =
    &[("SearchPath::detect_from(", "core/agents/tests/registry.rs")];

/// The files allowed to use the real agents, and the one allowed to name the patterns.
const LIVE: &str = "core/agent_host/tests/live.rs";
const GUARD: &str = "core/agents/tests/guard.rs";

/// Where the lift is defined and re-exported.
const LIFT_HOMES: &[&str] = &["core/shell_env/src/agent_fuse.rs", "core/agents/src/lib.rs"];

/// What in `text` (the source at `rel`, a path under `crates/`) starts or may start a real
/// agent. Comments are skipped. `is_test` is a file under `tests/`.
fn violations(rel: &Path, text: &str, is_test: bool) -> Vec<String> {
    let in_set = |paths: &[&str]| paths.iter().any(|p| rel == Path::new(p));
    if rel == Path::new(GUARD) {
        return Vec::new();
    }
    let code: String = text
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut out = Vec::new();
    if rel != Path::new(LIVE) && !in_set(LIFT_HOMES) {
        for p in LIFT.iter().filter(|p| code.contains(**p)) {
            out.push(format!("`{p}` (only live.rs may lift the fuse)"));
        }
    }
    if !is_test || rel == Path::new(LIVE) {
        return out;
    }
    for p in FORBIDDEN {
        if code.contains(p) {
            out.push(format!("`{p}`"));
        }
    }
    for (p, file) in FILE_ALLOWED {
        if code.contains(p) && rel != Path::new(file) {
            out.push(format!("`{p}` (allowed only in {file})"));
        }
    }
    // An injected probe is `probe: Some(..)`: a bare "probe" also matches `probe: None`, the
    // real `--version` lookup, and unrelated names.
    let own_lookup = code.contains("set_detection") || code.contains("probe: Some(");
    for p in NEEDS_OWN_LOOKUP {
        if code.contains(p) && !own_lookup {
            out.push(format!(
                "`{p}` without `set_detection` or an injected probe"
            ));
        }
    }
    out
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn no_source_reaches_the_real_agents() {
    // crates/core/agents -> crates
    let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates dir")
        .to_path_buf();
    let (mut tests, mut src) = (Vec::new(), Vec::new());
    for group in std::fs::read_dir(&crates).unwrap().flatten() {
        for krate in std::fs::read_dir(group.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            // Examples and benches are dev builds like tests: scanned as tests.
            for dir in ["tests", "examples", "benches"] {
                sources(&krate.path().join(dir), &mut tests);
            }
            sources(&krate.path().join("src"), &mut src);
        }
    }
    assert!(tests.len() > 100, "found only {} test files", tests.len());
    assert!(src.len() > 100, "found only {} src files", src.len());
    let mut bad = Vec::new();
    for (files, is_test) in [(tests, true), (src, false)] {
        for f in files {
            let rel = f.strip_prefix(&crates).unwrap_or(&f).to_path_buf();
            let text = std::fs::read_to_string(&f).unwrap_or_default();
            for v in violations(&rel, &text, is_test) {
                bad.push(format!("{}: {v}", rel.display()));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "sources that may run a real agent:\n{}",
        bad.join("\n")
    );
}

fn plant(rel: &str, text: &str, is_test: bool) -> Vec<String> {
    violations(Path::new(rel), text, is_test)
}

#[test]
fn a_planted_pattern_is_caught() {
    for planted in [
        "let g = AgentHostGlobal::installed();",
        "AgentHostGlobal { launcher, agents: None, cwd }",
        "let a = Agents::detect();",
        "let s = SearchPath::detect(Duration::from_secs(1));",
        "let s = SearchPath::detect_with(Duration::from_secs(1), None);",
        "let s = SearchPath::detect_from(shell, timeout);",
        "p.detect_agents(cx);",
        "let a = Agents::detect_with(&d);",
        "let a = Agents::detect_after_capture(&d);",
        "let d = Detection::default();",
    ] {
        assert!(
            !plant("ui/shell/tests/shell/x.rs", planted, true).is_empty(),
            "{planted}"
        );
    }
}

#[test]
fn a_planted_lift_outside_the_allowlist_is_caught_in_src_and_tests() {
    let call = "nv_agents::allow_real_agents_for_live_tests();";
    assert!(!plant("ui/shell/src/x.rs", call, false).is_empty());
    assert!(!plant("ui/shell/tests/shell/x.rs", call, true).is_empty());
    assert!(!plant("ui/shell/src/x.rs", "lift_for_live_tests();", false).is_empty());
    // Its definition, its re-export and live.rs are allowed.
    assert!(plant("core/agents/src/lib.rs", call, false).is_empty());
    assert!(
        plant(
            "core/shell_env/src/agent_fuse.rs",
            "pub fn lift_for_live_tests() {}",
            false
        )
        .is_empty()
    );
    assert!(plant("core/agent_host/tests/live.rs", call, true).is_empty());
}

#[test]
fn paths_match_component_wise_not_by_suffix() {
    let call = "nv_agents::allow_real_agents_for_live_tests();";
    // A lookalike path is not the allowed one.
    assert!(!plant("core/fake_agent_host/tests/live.rs", call, true).is_empty());
    assert!(!plant("core/agent_host/tests/live.rs.bak/x.rs", call, true).is_empty());
    assert!(!plant("ui/x/core/agents/src/lib.rs", call, false).is_empty());
    assert!(
        !plant(
            "core/other/tests/registry.rs",
            "SearchPath::detect_from(s, t)",
            true
        )
        .is_empty()
    );
    assert!(
        plant(
            "core/agents/tests/registry.rs",
            "SearchPath::detect_from(s, t)",
            true
        )
        .is_empty()
    );
}

#[test]
fn a_detection_whose_probe_is_none_or_only_a_name_is_caught() {
    let t = |text| plant("ui/shell/tests/shell/x.rs", text, true);
    assert!(
        !t("Agents::detect_with(&Detection { probe: None, fallback: None, config: None })")
            .is_empty()
    );
    assert!(!t("fn busy_update_probe_for_test() {}\nAgents::detect_with(&d);").is_empty());
}

#[test]
fn a_detection_with_its_own_lookup_and_a_comment_are_not_flagged() {
    let t = |text| plant("ui/shell/tests/shell/x.rs", text, true);
    assert!(t("p.set_detection(d);\np.detect_agents(cx);").is_empty());
    assert!(t("Agents::detect_with(&Detection { probe: Some(probe), ..d })").is_empty());
    assert!(t("// Agents::detect( is what the app does\nlet x = 1;").is_empty());
    assert!(t("d.installed()").is_empty());
}
