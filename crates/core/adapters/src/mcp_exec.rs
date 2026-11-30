//! The exec shim that starts a Codex MCP server with its own `env` (P7E-C2-F1 I-1): the app
//! binary run as `notvscode --exec-mcp-server <spec>` reads the server's spec file (`{command,
//! args, env}`, `0600`, written by [`crate::mcp_args::codex_args_in`]), sets exactly that env
//! over the inherited one and `exec`s the command. No shell is involved, so no byte of a value,
//! the command or an arg is ever parsed, whatever the locale.
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, ffi::OsString, fs, io::Read, path::Path, process::Command};

/// The app binary's hidden argument that runs the shim; the spec path is the only other one.
pub const EXEC_MCP_ARG: &str = "--exec-mcp-server";

/// A spec larger than this is refused: a command line that big would not `exec` anyway.
const MAX_SPEC_BYTES: u64 = 4 * 1024 * 1024;

/// One stdio MCP server, as the shim starts it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpExecSpec {
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

/// Why variable `name` cannot be set, if it cannot: the name must match
/// `^[A-Za-z_][A-Za-z0-9_]*$`.
pub fn env_name_refusal(name: &str) -> Option<&'static str> {
    let mut bytes = name.bytes();
    let valid = bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if valid {
        None
    } else if name.contains('\0') {
        Some("its name contains a NUL character")
    } else {
        Some("it is not a valid variable name")
    }
}

/// Why a variable with `value` cannot be set, if it cannot.
pub fn env_value_refusal(value: &str) -> Option<&'static str> {
    value
        .contains('\0')
        .then_some("its value contains a NUL character")
}

/// Why a server with `command` and `args` cannot be started, if it cannot.
pub fn command_refusal(command: &str, args: &[String]) -> Option<&'static str> {
    if command.is_empty() {
        Some("its command is empty")
    } else if command.contains('\0') {
        Some("its command contains a NUL character")
    } else if args.iter().any(|a| a.contains('\0')) {
        Some("one of its arguments contains a NUL character")
    } else {
        None
    }
}

/// `s` for a notice: a NUL is shown as `\0`.
fn shown(s: &str) -> String {
    s.replace('\0', "\\0")
}

/// The notice for variable `key` of MCP server `server` that is not passed (ours).
pub fn env_not_passed_notice(server: &str, key: &str, why: &str) -> String {
    format!(
        "MCP server '{}' environment variable '{}' was not passed because {why}.",
        shown(server),
        shown(key)
    )
}

/// The notice for MCP server `server` that is not started (ours).
pub fn server_not_started_notice(server: &str, why: &str) -> String {
    format!(
        "MCP server '{}' was not started because {why}.",
        shown(server)
    )
}

impl McpExecSpec {
    /// The first reason this spec cannot be run, if any.
    pub fn validate(&self) -> Result<(), String> {
        if let Some(why) = command_refusal(&self.command, &self.args) {
            return Err(format!("the server cannot start because {why}"));
        }
        for (name, value) in &self.env {
            if let Some(why) = env_name_refusal(name).or_else(|| env_value_refusal(value)) {
                return Err(format!(
                    "variable '{}' cannot be set because {why}",
                    shown(name)
                ));
            }
        }
        Ok(())
    }

    /// The server's process: the command (a path or a name looked up on the resulting
    /// `PATH`, never an option, even when it starts with `-`), its args, and the spec's env
    /// over the inherited one.
    pub fn command(&self) -> Command {
        let mut cmd = Command::new(&self.command);
        cmd.args(&self.args).envs(&self.env);
        cmd
    }
}

/// Read and validate the spec at `path`.
pub fn load(path: &Path) -> Result<McpExecSpec, String> {
    let shown_path = path.display();
    let file = fs::File::open(path).map_err(|e| format!("cannot open {shown_path}: {e}"))?;
    let mut raw = Vec::new();
    file.take(MAX_SPEC_BYTES + 1)
        .read_to_end(&mut raw)
        .map_err(|e| format!("cannot read {shown_path}: {e}"))?;
    if raw.len() as u64 > MAX_SPEC_BYTES {
        return Err(format!("{shown_path} is too large"));
    }
    let spec: McpExecSpec =
        serde_json::from_slice(&raw).map_err(|e| format!("{shown_path} is not a spec: {e}"))?;
    spec.validate()
        .map_err(|why| format!("{shown_path}: {why}"))?;
    Ok(spec)
}

/// Parse the shim's arguments (following [`EXEC_MCP_ARG`]) and load/validate the spec without
/// calling `exec`. On failure returns `(exit_code, message)` for stderr.
pub fn parse_and_load(args: &[OsString]) -> Result<McpExecSpec, (i32, String)> {
    let [spec] = args else {
        return Err((2, "expected exactly one spec path".into()));
    };
    load(Path::new(spec)).map_err(|why| (1, why))
}

/// The shim's entry point. `args` follow [`EXEC_MCP_ARG`] and must be just the spec path.
/// On success the process becomes the server and this never returns; otherwise the reason
/// is on stderr (Codex logs a server's stderr) and the exit code is returned. Nothing is
/// written to stdout: it is the server's MCP channel.
pub fn main(args: &[OsString]) -> i32 {
    let spec = match parse_and_load(args) {
        Ok(spec) => spec,
        Err((code, why)) => {
            eprintln!("notvscode {EXEC_MCP_ARG}: {why}");
            return code;
        }
    };
    exec(spec)
}

#[cfg(unix)]
fn exec(spec: McpExecSpec) -> i32 {
    use std::os::unix::process::CommandExt;
    let err = spec.command().exec();
    eprintln!(
        "notvscode {EXEC_MCP_ARG}: cannot run {}: {err}",
        shown(&spec.command)
    );
    127
}

#[cfg(not(unix))]
fn exec(spec: McpExecSpec) -> i32 {
    match spec.command().status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(err) => {
            eprintln!(
                "notvscode {EXEC_MCP_ARG}: cannot run {}: {err}",
                shown(&spec.command)
            );
            127
        }
    }
}
