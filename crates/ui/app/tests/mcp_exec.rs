//! Codex MCP servers started through the app binary's exec shim (P7E-C2-F1 I-1): each entry
//! Codex gets is run here as Codex runs it (`command` and `args` from its `-c` overrides), and
//! the server (`printenv` or `echo`) shows what it received. No shell parses any value, so the
//! bytes arrive as written whatever the locale.
#![cfg(unix)]

use nv_acp::schema::v1::{EnvVariable, McpServer, McpServerStdio};
use nv_adapters::{
    mcp_args::{McpExec, codex_args_in},
    mcp_exec::EXEC_MCP_ARG,
};
use std::{
    path::Path,
    process::{Command, Output},
};

const PAYLOAD: &str = "$(echo INJECTED-RAN >&2)";

/// The TOML basic string at the start of `s` (as `toml_string` writes it), and the rest.
fn toml_basic(s: &str) -> (String, &str) {
    let mut chars = s.strip_prefix('"').expect("a TOML string").char_indices();
    let mut out = String::new();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return (out, &s[i + 2..]),
            '\\' => match chars.next().expect("an escape").1 {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'b' => out.push('\u{08}'),
                'f' => out.push('\u{0C}'),
                'u' => {
                    let hex: String = (0..4).map(|_| chars.next().unwrap().1).collect();
                    out.push(char::from_u32(u32::from_str_radix(&hex, 16).unwrap()).unwrap());
                }
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    panic!("unterminated TOML string: {s}");
}

/// Server `key`'s `command` and `args`, from Codex's `-c` overrides.
fn entry(args: &[String], key: &str) -> (String, Vec<String>) {
    let mut command = None;
    let mut list = Vec::new();
    for a in args {
        if let Some(v) = a.strip_prefix(&format!("mcp_servers.{key}.command=")) {
            command = Some(toml_basic(v).0);
        } else if let Some(v) = a.strip_prefix(&format!("mcp_servers.{key}.args=")) {
            let mut rest = v.strip_prefix('[').unwrap();
            while rest.starts_with('"') {
                let (item, after) = toml_basic(rest);
                list.push(item);
                rest = after.strip_prefix(',').unwrap_or(after);
            }
        }
    }
    (command.expect("a command"), list)
}

/// Run server `key` as Codex does, with only `PATH` and `locale` (as `LANG`) inherited.
fn run_as_codex(args: &[String], key: &str, locale: Option<&str>) -> Output {
    let (command, argv) = entry(args, key);
    let mut cmd = Command::new(command);
    cmd.args(argv).env_clear().env("PATH", "/usr/bin:/bin");
    if let Some(locale) = locale {
        cmd.env("LANG", locale);
    }
    cmd.output().expect("the server starts")
}

fn stdio(name: &str, command: &str, args: &[&str], env: &[(&str, &str)]) -> McpServer {
    McpServer::Stdio(
        McpServerStdio::new(name, command)
            .args(args.iter().map(|a| a.to_string()).collect())
            .env(env.iter().map(|(k, v)| EnvVariable::new(*k, *v)).collect()),
    )
}

/// The shim under test: this build's app binary, never an installed app.
fn exec_in(dir: &Path) -> McpExec {
    McpExec {
        dir: dir.to_path_buf(),
        shim: env!("CARGO_BIN_EXE_notvscode").into(),
    }
}

fn codex_entries(dir: &Path, servers: &[McpServer]) -> nv_adapters::mcp_args::CodexMcp {
    codex_args_in(Some(&exec_in(dir)), servers).unwrap()
}

fn assert_exact(out: &Output, expected: &str) {
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr.contains("INJECTED-RAN"),
        "a value ran as code: {stderr}"
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stdout), expected, "{stderr}");
}

/// `names`' lines (`NAME=value`) of a plain `printenv` server's output, in that order (BSD
/// `printenv` takes one name at most).
fn assert_printed(out: &Output, names: &[&str], expected: &[&str]) {
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr.contains("INJECTED-RAN"),
        "a value ran as code: {stderr}"
    );
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let printed: Vec<&str> = names
        .iter()
        .map(|n| {
            stdout
                .lines()
                .find_map(|l| l.strip_prefix(&format!("{n}=")))
                .unwrap_or("<unset>")
        })
        .collect();
    assert_eq!(printed, expected, "{stdout}{stderr}");
}

#[test]
fn values_and_args_ending_in_cjk_bytes_arrive_byte_exact_under_euc_locales() {
    let dir = tempfile::tempdir().unwrap();
    let env = [("A", "ち"), ("B", PAYLOAD), ("C", "ち")];
    let with_locale = [("LC_ALL", "ko_KR.eucKR"), env[0], env[1], env[2]];
    let servers = vec![
        stdio("inherited", "/usr/bin/printenv", &[], &env),
        stdio("own", "/usr/bin/printenv", &[], &with_locale),
        stdio(
            "args",
            "/bin/echo",
            &["/Users/u/データー", "--x", PAYLOAD, "ち"],
            &[("LC_ALL", "ja_JP.eucJP")],
        ),
        stdio(
            "dir",
            "/usr/bin/printenv",
            &["DIR"],
            &[("DIR", "/Users/u/データー")],
        ),
    ];
    let mcp = codex_entries(dir.path(), &servers);
    assert!(mcp.notices.is_empty(), "{:?}", mcp.notices);
    // Codex runs the shim with the spec path as its only operand; no value is in argv.
    let (command, argv) = entry(&mcp.args, "dir");
    assert_eq!(command, env!("CARGO_BIN_EXE_notvscode"));
    assert_eq!(argv.len(), 2);
    assert_eq!(argv[0], EXEC_MCP_ARG);
    assert_eq!(Path::new(&argv[1]).parent(), Some(dir.path()));
    for a in &mcp.args {
        assert!(!a.contains('ち') && !a.contains("INJECTED"), "{a}");
    }

    let expected = ["ち", PAYLOAD, "ち"];
    assert_printed(
        &run_as_codex(&mcp.args, "inherited", Some("ko_KR.eucKR")),
        &["A", "B", "C"],
        &expected,
    );
    assert_printed(
        &run_as_codex(&mcp.args, "own", None),
        &["A", "B", "C"],
        &expected,
    );
    assert_exact(
        &run_as_codex(&mcp.args, "args", Some("ja_JP.eucJP")),
        &format!("/Users/u/データー --x {PAYLOAD} ち\n"),
    );
    assert_exact(
        &run_as_codex(&mcp.args, "dir", Some("ja_JP.eucJP")),
        "/Users/u/データー\n",
    );
}

#[test]
fn bash_read_only_names_are_passed_through() {
    let dir = tempfile::tempdir().unwrap();
    let servers = vec![stdio(
        "ro",
        "/usr/bin/printenv",
        &[],
        &[
            ("SHELLOPTS", "braceexpand"),
            ("UID", "4242"),
            ("EUID", "4243"),
            ("PPID", "1"),
        ],
    )];
    let mcp = codex_entries(dir.path(), &servers);
    assert_printed(
        &run_as_codex(&mcp.args, "ro", None),
        &["SHELLOPTS", "UID", "EUID", "PPID"],
        &["braceexpand", "4242", "4243", "1"],
    );
}

/// Run the shim on its own with `args` after [`EXEC_MCP_ARG`].
fn run_shim(args: &[&Path]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_notvscode"))
        .arg(EXEC_MCP_ARG)
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .output()
        .unwrap()
}

#[test]
fn the_shim_refuses_a_spec_it_cannot_run_exactly_and_starts_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let cases = [
        (
            r#"{"command":"/usr/bin/printenv","args":["A"],"env":{"A":"x\u0000y"}}"#,
            "variable 'A' cannot be set because its value contains a NUL character",
        ),
        (
            r#"{"command":"/usr/bin/printenv","args":[],"env":{"A\u0000B":"x"}}"#,
            "variable 'A\\0B' cannot be set because its name contains a NUL character",
        ),
        (
            r#"{"command":"/usr/bin/printenv","args":[],"env":{"my-key":"x"}}"#,
            "variable 'my-key' cannot be set because it is not a valid variable name",
        ),
        (
            r#"{"command":"/usr/bin/printenv\u0000x","args":[],"env":{}}"#,
            "its command contains a NUL character",
        ),
        (
            r#"{"command":"/usr/bin/printenv","args":["A\u0000"],"env":{"A":"x"}}"#,
            "one of its arguments contains a NUL character",
        ),
        (
            r#"{"command":"","args":[],"env":{}}"#,
            "its command is empty",
        ),
    ];
    for (ix, (spec, why)) in cases.iter().enumerate() {
        let path = dir.path().join(format!("spec-{ix}.json"));
        std::fs::write(&path, spec).unwrap();
        let out = run_shim(&[&path]);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{spec}: {out:?}");
        assert!(out.stdout.is_empty(), "{spec} ran: {out:?}");
        assert!(stderr.contains(why), "{spec}: {stderr}");
    }
    // Only a spec path: none, two, or a missing file start nothing.
    let missing = dir.path().join("missing.json");
    assert_eq!(run_shim(&[]).status.code(), Some(2));
    assert_eq!(run_shim(&[&missing, &missing]).status.code(), Some(2));
    let out = run_shim(&[&missing]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
}

#[test]
fn a_spec_is_a_new_0600_file_and_holds_the_values_argv_does_not() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let servers = vec![stdio(
        "fs",
        "/usr/bin/printenv",
        &["TOKEN"],
        &[("TOKEN", "top-secret")],
    )];
    let mcp = codex_entries(dir.path(), &servers);
    assert_eq!(mcp.specs.len(), 1);
    let spec = mcp.specs[0].path().to_path_buf();
    let mode = std::fs::metadata(&spec).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "expected 0600, got {mode:o}");
    for a in &mcp.args {
        assert!(!a.contains("top-secret"), "secret in argv: {a}");
    }
    assert_exact(&run_as_codex(&mcp.args, "fs", None), "top-secret\n");
    drop(mcp);
    assert!(!spec.exists(), "the spec outlived its handle");
}

#[test]
fn a_command_starting_with_a_dash_is_just_a_name_on_the_path() {
    let dir = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink("/bin/echo", bin.path().join("-echo")).unwrap();
    let path = format!("{}:/usr/bin:/bin", bin.path().display());
    let servers = vec![stdio("dash", "-echo", &["hi"], &[("PATH", &path)])];
    let mcp = codex_entries(dir.path(), &servers);
    assert_exact(&run_as_codex(&mcp.args, "dash", None), "hi\n");
}
