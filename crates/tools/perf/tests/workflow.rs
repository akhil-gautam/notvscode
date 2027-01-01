//! The CI files, read as text (no YAML dependency): what the perf plan needs from them.
use nv_perf::baseline::Baselines;
use std::path::Path;

fn read(path: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    std::fs::read_to_string(root.join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

#[test]
fn ci_core_job_lists_the_pure_crates() {
    let ci = read(".github/workflows/ci.yml");
    let line = |start: &str| {
        ci.lines()
            .find(|l| l.contains(start))
            .unwrap_or_else(|| panic!("no `{start}` line"))
            .split_whitespace()
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    for start in [
        "cargo test --no-fail-fast -p nv_command",
        "cargo clippy -p nv_command",
    ] {
        let words = line(start);
        for name in [
            "nv_launch",
            "nv_regex",
            "nv_process",
            "nv_output",
            "nv_shell_env",
            "nv_fuzz",
            "nv_parity_diff",
        ] {
            assert!(words.iter().any(|w| w == name), "{name} not in `{start}`");
        }
        assert!(!words.iter().any(|w| w == "nv_perf"), "nv_perf needs gpui");
    }
}

#[test]
fn ci_checks_the_probe_and_the_scripts() {
    let ci = read(".github/workflows/ci.yml");
    assert!(ci.contains("cargo clippy -p notvscode --all-targets --features probe -- -D warnings"));
    for script in ["test-launcher.sh", "test-bundle.sh", "test-perf-scripts.sh"] {
        assert!(ci.contains(&format!("scripts/{script}")), "{script}");
    }
}

#[test]
fn perf_workflow_has_the_three_triggers() {
    let perf = read(".github/workflows/perf.yml");
    for part in [
        "schedule:",
        "cron: \"17 3 * * *\"",
        "types: [labeled]",
        "github.event.label.name == 'perf'",
        "workflow_dispatch:",
    ] {
        assert!(perf.contains(part), "{part}");
    }
}

#[test]
fn perf_job_runs_on_our_mac_and_never_for_a_fork() {
    let perf = read(".github/workflows/perf.yml");
    for part in [
        "runs-on: [self-hosted, macOS, perf]",
        "concurrency: perf-mac-mini",
        "timeout-minutes: 90",
        "github.event.pull_request.head.repo.full_name == github.repository",
    ] {
        assert!(perf.contains(part), "{part}");
    }
}

#[test]
fn perf_workflow_runs_the_gate_and_uploads() {
    let perf = read(".github/workflows/perf.yml");
    for part in [
        "scripts/perf/run-all.sh",
        "perf-gate\" check",
        "--baselines perf/baselines.json --run \"$PERF_WORK/run.json\"",
        "upload-artifact",
        "if: always()",
    ] {
        assert!(perf.contains(part), "{part}");
    }
}

#[test]
fn ci_never_pushes_baselines() {
    for file in ["ci.yml", "perf.yml"] {
        let text = read(&format!(".github/workflows/{file}"));
        assert!(
            !text.contains("git push") && !text.contains("git commit"),
            "{file}"
        );
        assert!(!text.contains("contents: write"), "{file}");
    }
}

#[test]
fn docs_perf_lists_every_metric() {
    let docs = read("docs/perf.md");
    let base = Baselines::parse(&read("perf/baselines.json")).unwrap();
    for name in base.metrics.keys() {
        assert!(
            docs.contains(&format!("`{name}`")),
            "{name} is not in docs/perf.md"
        );
    }
}
