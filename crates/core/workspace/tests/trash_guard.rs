//! No source reaches the user's real Trash except through the fused `move_to_trash`
//! (P7-TRASH-FUSE, second layer). The fuse (`NV_TEST_NO_REAL_TRASH`) diverts at run time; this
//! reads every source and manifest under `crates/` and fails on:
//! - the `trash` crate or the macOS Trash APIs outside `core/workspace/src/ops.rs`;
//! - a manifest other than nv_workspace's that depends on `trash`;
//! - any source but the fuse and its test naming the fuse's variable (a lift: set, removed,
//!   overridden for a child);
//! - a test using `env_clear(` (which drops the fuse's variable from a spawned child without
//!   naming it);
//! - a test calling `move_to_trash` in a file that makes no temp dir.
use std::path::{Path, PathBuf};

/// The real Trash, by any route.
const REAL_TRASH: &[&str] = &[
    "trash::",
    "use trash",
    "TrashContext",
    "DeleteMethod",
    "trashItem",
    "NSFileManager",
    "recycleURLs",
    "/usr/bin/trash",
    "\"trash\"",
    "osascript",
    "\"Finder\"",
    "NSWorkspace",
    "FSMoveObjectToTrash",
    "::trash as",
    "::trash::",
    "crate trash",
];

/// Narrow string false positives (`"trash"` icon/codicon names and the Shell Command
/// installer's `osascript` elevation): each pattern is allowed only in these files.
const REAL_TRASH_ALLOW: &[(&str, &[&str])] = &[
    (
        "\"trash\"",
        &[
            "ui/agent_panel/src/codicon.rs",
            "ui/icons/src/lib.rs",
            "core/chat/src/transcript.rs",
        ],
    ),
    (
        "osascript",
        &[
            "core/launch/src/install.rs",
            "core/launch/tests/install.rs",
            "ui/shell/src/shell_command.rs",
            "ui/shell/tests/shell/shell_command.rs",
        ],
    ),
];

/// The one file that may call the real Trash.
const TRASH_HOME: &str = "core/workspace/src/ops.rs";

/// The fuse's variable, by value and by name.
const FUSE_NAMES: &[&str] = &["NV_TEST_NO_REAL_TRASH", "NO_REAL_TRASH_VAR"];

/// The files that may name the fuse's variable.
const FUSE_HOMES: &[&str] = &[
    "core/workspace/src/trash_fuse.rs",
    "core/workspace/tests/trash_fuse.rs",
];

const GUARD: &str = "core/workspace/tests/trash_guard.rs";

/// What in `text` (the source at `rel`, a path under `crates/`) may reach the real Trash.
/// Comment lines are skipped. `is_test` is a file under `tests/`, `examples/` or `benches/`.
fn violations(rel: &Path, text: &str, is_test: bool) -> Vec<String> {
    let is = |p: &str| rel == Path::new(p);
    if is(GUARD) {
        return Vec::new();
    }
    let code: String = text
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut out = Vec::new();
    if !is(TRASH_HOME) {
        for p in REAL_TRASH.iter().filter(|p| code.contains(**p)) {
            let allowed = REAL_TRASH_ALLOW
                .iter()
                .find(|(pat, _)| pat == p)
                .is_some_and(|(_, files)| files.iter().any(|f| is(f)));
            if !allowed {
                out.push(format!("`{p}` (only {TRASH_HOME} may reach the Trash)"));
            }
        }
    }
    if !FUSE_HOMES.iter().any(|h| is(h)) {
        for p in FUSE_NAMES.iter().filter(|p| code.contains(**p)) {
            out.push(format!("`{p}` (nothing may lift the Trash fuse)"));
        }
    }
    if is_test && !is("core/agents/tests/guard.rs") && code.contains("env_clear(") {
        out.push("`env_clear(` in a test (it drops the fuse's variable)".to_string());
    }
    if is_test && code.contains("move_to_trash(") && !code.contains("tempdir") {
        out.push("`move_to_trash(` in a test that makes no temp dir".to_string());
    }
    out
}

/// What in the manifest at `rel` (a path under the repository) depends on `trash`: any
/// `trash` key, except nv_workspace's dependency and the workspace's version.
fn manifest_violations(rel: &Path, text: &str) -> Vec<String> {
    let mut section = String::new();
    let mut out = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line.trim_matches(['[', ']']).to_string();
            continue;
        }
        let key = line.split(['=', '.', ' ']).next().unwrap_or("");
        let key = key.trim_matches('"');
        let in_table = section.ends_with(".trash") || section == "dependencies.trash";
        if key != "trash" && !in_table {
            continue;
        }
        let allowed = (rel == Path::new("crates/core/workspace/Cargo.toml")
            && section == "dependencies")
            || (rel == Path::new("Cargo.toml") && section == "workspace.dependencies");
        if !allowed {
            out.push(format!("[{section}] `{line}`"));
        }
    }
    out
}

fn files(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            if p.file_name().is_some_and(|n| n == "target") {
                continue;
            }
            files(&p, ext, out);
        } else if p
            .file_name()
            .is_some_and(|n| n.to_string_lossy().ends_with(ext))
        {
            out.push(p);
        }
    }
}

fn repo() -> PathBuf {
    // crates/core/workspace -> the repository
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .expect("repository")
        .to_path_buf()
}

#[test]
fn no_source_reaches_the_real_trash() {
    let crates = repo().join("crates");
    let mut rs = Vec::new();
    files(&crates, ".rs", &mut rs);
    assert!(rs.len() > 300, "found only {} sources", rs.len());
    let mut bad = Vec::new();
    for f in rs {
        let rel = f.strip_prefix(&crates).unwrap_or(&f).to_path_buf();
        let is_test = rel
            .components()
            .any(|c| ["tests", "examples", "benches"].contains(&&*c.as_os_str().to_string_lossy()));
        let text = std::fs::read_to_string(&f).unwrap_or_default();
        for v in violations(&rel, &text, is_test) {
            bad.push(format!("{}: {v}", rel.display()));
        }
    }
    assert!(
        bad.is_empty(),
        "sources that may reach the real Trash:\n{}",
        bad.join("\n")
    );
}

#[test]
fn only_nv_workspace_depends_on_the_trash_crate() {
    let root = repo();
    let mut manifests = vec![root.join("Cargo.toml")];
    files(&root.join("crates"), "Cargo.toml", &mut manifests);
    assert!(
        manifests.len() > 20,
        "found only {} manifests",
        manifests.len()
    );
    let mut bad = Vec::new();
    for m in manifests {
        let rel = m.strip_prefix(&root).unwrap_or(&m).to_path_buf();
        for v in manifest_violations(&rel, &std::fs::read_to_string(&m).unwrap()) {
            bad.push(format!("{}: {v}", rel.display()));
        }
    }
    assert!(
        bad.is_empty(),
        "manifests with `trash`:\n{}",
        bad.join("\n")
    );
}

fn plant(rel: &str, text: &str, is_test: bool) -> Vec<String> {
    violations(Path::new(rel), text, is_test)
}

#[test]
fn a_planted_real_trash_call_is_caught_outside_ops_rs() {
    for planted in [
        "let ctx = trash::TrashContext::default();",
        "use trash::delete;",
        "ctx.set_delete_method(DeleteMethod::Finder);",
        "msg_send![fm, trashItemAtURL: url]",
        "let fm = NSFileManager::defaultManager();",
        "ws.recycleURLs(urls)",
        "::trash::delete(p)",
        "use ::trash as t;",
        "use ::trash as trash2;",
        "extern crate trash as t;",
        "let t = Command::new(\"/usr/bin/trash\").arg(p);",
        "let t = Command::new(\"trash\").arg(p);",
        "let t = Command::new(\"osascript\").arg(\"-e\");",
        "let t = Command::new(\"/usr/bin/osascript\");",
        r#"tell application "Finder" to delete f"#,
        "NSWorkspace.sharedWorkspace().recycleURLs(u)",
        "FSMoveObjectToTrash(src, dst)",
    ] {
        assert!(
            !plant("ui/shell/src/x.rs", planted, false).is_empty(),
            "{planted}"
        );
        assert!(
            !plant("ui/shell/tests/shell/x.rs", planted, true).is_empty(),
            "{planted}"
        );
        assert!(plant(TRASH_HOME, planted, false).is_empty(), "{planted}");
    }
    // A comment and the fuse's own names are not calls.
    assert!(
        plant(
            "ui/shell/src/x.rs",
            "// trash::TrashContext is in ops.rs",
            false
        )
        .is_empty()
    );
    assert!(
        plant(
            "ui/shell/src/x.rs",
            "nv_workspace::trash_fuse::fake_trash_dir()",
            false
        )
        .is_empty()
    );
}

#[test]
fn a_planted_lift_of_the_fuse_is_caught() {
    for planted in [
        r#"unsafe { std::env::remove_var("NV_TEST_NO_REAL_TRASH") }"#,
        r#"unsafe { std::env::set_var("NV_TEST_NO_REAL_TRASH", "0") }"#,
        r#"Command::new(exe).env_remove("NV_TEST_NO_REAL_TRASH")"#,
        "cmd.env(nv_workspace::trash_fuse::NO_REAL_TRASH_VAR, \"0\");",
    ] {
        assert!(
            !plant("ui/shell/tests/shell/x.rs", planted, true).is_empty(),
            "{planted}"
        );
        assert!(
            !plant("core/workspace/src/ops.rs", planted, false).is_empty(),
            "{planted}"
        );
    }
    let read = "std::env::var_os(NO_REAL_TRASH_VAR)";
    assert!(plant("core/workspace/src/trash_fuse.rs", read, false).is_empty());
    assert!(plant("core/workspace/tests/trash_fuse.rs", read, true).is_empty());
    // A lookalike path is not the fuse's home.
    assert!(!plant("core/workspace/src/trash_fuse.rs.bak/x.rs", read, false).is_empty());
}

#[test]
fn a_test_trashing_without_a_temp_dir_is_caught() {
    let call = "nv_workspace::move_to_trash(&p, &ws).unwrap();";
    assert!(!plant("ui/shell/tests/shell/x.rs", call, true).is_empty());
    assert!(
        plant(
            "ui/shell/tests/shell/x.rs",
            &format!("let d = tempfile::tempdir();\n{call}"),
            true
        )
        .is_empty()
    );
    // App code calls it with the user's paths.
    assert!(plant("ui/shell/src/x.rs", call, false).is_empty());
}

#[test]
fn a_planted_trash_dependency_is_caught() {
    let m = |rel: &str, text: &str| manifest_violations(Path::new(rel), text);
    assert!(
        !m(
            "crates/ui/shell/Cargo.toml",
            "[dependencies]\ntrash.workspace = true\n"
        )
        .is_empty()
    );
    assert!(
        !m(
            "crates/ui/shell/Cargo.toml",
            "[dev-dependencies]\ntrash = \"5\"\n"
        )
        .is_empty()
    );
    assert!(
        !m(
            "crates/ui/shell/Cargo.toml",
            "[target.'cfg(target_os = \"macos\")'.dependencies]\ntrash = { version = \"5\" }\n"
        )
        .is_empty()
    );
    assert!(
        !m(
            "crates/ui/shell/Cargo.toml",
            "[dependencies.trash]\nversion = \"5\"\n"
        )
        .is_empty()
    );
    assert!(!m("Cargo.toml", "[dependencies]\ntrash = \"5\"\n").is_empty());
    assert!(
        m(
            "crates/core/workspace/Cargo.toml",
            "[dependencies]\ntrash.workspace = true\n"
        )
        .is_empty()
    );
    assert!(m("Cargo.toml", "[workspace.dependencies]\ntrash = \"5\"\n").is_empty());
    assert!(
        m(
            "crates/ui/shell/Cargo.toml",
            "[dependencies]\ntrashy-names = \"1\"\nnv_workspace.workspace = true\n"
        )
        .is_empty()
    );
}

#[test]
fn planted_allowlisted_false_positives_are_only_allowed_in_their_own_files() {
    for (file, code) in [
        (
            "core/launch/src/install.rs",
            r#"Command::new("/usr/bin/osascript")"#,
        ),
        (
            "core/launch/tests/install.rs",
            r#"let s = "osascript -e 'x'";"#,
        ),
        ("ui/shell/src/shell_command.rs", r#"let s = "'osascript'";"#),
        (
            "ui/shell/tests/shell/shell_command.rs",
            r#"let s = "'osascript'";"#,
        ),
        ("ui/agent_panel/src/codicon.rs", r#"TRASH = "trash""#),
        ("ui/icons/src/lib.rs", r#"Trash = "trash""#),
        (
            "core/chat/src/transcript.rs",
            r#"ToolKind::Delete => "trash","#,
        ),
    ] {
        assert!(plant(file, code, false).is_empty(), "{file}: {code}");
    }
    for code in [
        r#"Command::new("/usr/bin/osascript")"#,
        r#"let t = "trash";"#,
        r#"Command::new("trash")"#,
    ] {
        assert!(
            !plant("ui/shell/tests/shell/other.rs", code, true).is_empty(),
            "not allowlisted outside its file: {code}"
        );
    }
}

#[test]
fn a_test_with_env_clear_is_caught() {
    let code = r#"Command::new(env!("CARGO_BIN_EXE_notvscode")).env_clear()"#;
    assert!(!plant("ui/shell/tests/shell/x.rs", code, true).is_empty());
    assert!(plant("ui/shell/src/x.rs", code, false).is_empty());
}
