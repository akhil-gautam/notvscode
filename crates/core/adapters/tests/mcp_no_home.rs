//! Single-test binary so mutating `HOME`/`TMPDIR` cannot race with other tests.
//! Verifies that MCP spec and config writers never fall back to `temp_dir()` (`/tmp`) when
//! the app cache dir (`$HOME/Library/Caches/notvscode/mcp-config`) is unavailable (m-5).
use nv_acp::schema::v1::{EnvVariable, McpServer, McpServerStdio};
use nv_adapters::mcp_args::{McpExec, codex_args, write_claude_config};
use std::fs;

#[test]
fn missing_home_fails_without_writing_to_temp_dir() {
    let fake_tmp = tempfile::tempdir().expect("tempdir");
    // SAFETY: this integration test binary contains only this single test, so no other test
    // threads read or mutate the process environment concurrently.
    unsafe {
        std::env::remove_var("HOME");
        std::env::set_var("TMPDIR", fake_tmp.path());
    }

    let with_env = vec![McpServer::Stdio(
        McpServerStdio::new("srv", "/bin/echo").env(vec![EnvVariable::new("SECRET", "val")]),
    )];
    let without_env = vec![McpServer::Stdio(McpServerStdio::new("plain", "/bin/echo"))];

    let app_err = McpExec::app().expect_err("McpExec::app must fail when HOME is unset");
    assert!(
        app_err.to_string().contains("HOME"),
        "error should explain why cache dir is unavailable: {app_err}"
    );

    let codex_err = codex_args(&with_env).expect_err("codex_args must fail when HOME is unset");
    assert!(
        codex_err.to_string().contains("HOME"),
        "codex_args error should mention HOME: {codex_err}"
    );

    let claude_err = write_claude_config(&with_env)
        .expect_err("write_claude_config must fail when HOME is unset");
    assert!(
        claude_err.to_string().contains("HOME"),
        "write_claude_config error should mention HOME: {claude_err}"
    );

    // Servers that do not need a file still succeed without HOME.
    assert!(codex_args(&without_env).is_ok());
    assert!(write_claude_config(&[]).unwrap().is_none());

    // Nothing was written to TMPDIR (no `/tmp` fallback).
    let entries: Vec<_> = fs::read_dir(fake_tmp.path())
        .expect("read TMPDIR")
        .collect();
    assert!(
        entries.is_empty(),
        "must not write anything to TMPDIR when HOME is unset: {entries:?}"
    );
}
