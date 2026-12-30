//! Translating ACP [`McpServer`] definitions into bridge launch configuration for Claude Code
//! and Codex without exposing MCP `env` values or `headers` in process argv (pre-audit T18-04).
use crate::mcp_exec::{
    EXEC_MCP_ARG, McpExecSpec, command_refusal, env_name_refusal, env_not_passed_notice,
    env_value_refusal, server_not_started_notice,
};
use agent_client_protocol_schema::v1::{McpServer, McpServerStdio};
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

/// Build the compact JSON document that `claude --mcp-config <file>` reads:
/// `{"mcpServers": { "<name>": { ... } }}`. Returns `None` when `servers` is empty.
pub fn claude_config_json(servers: &[McpServer]) -> Option<String> {
    if servers.is_empty() {
        return None;
    }
    let mut map = Map::new();
    for server in servers {
        match server {
            McpServer::Stdio(s) => {
                let mut env = Map::new();
                for e in &s.env {
                    env.insert(e.name.clone(), Value::String(e.value.clone()));
                }
                map.insert(
                    s.name.clone(),
                    json!({
                        "type": "stdio",
                        "command": s.command.to_string_lossy(),
                        "args": s.args,
                        "env": Value::Object(env),
                    }),
                );
            }
            McpServer::Http(h) => {
                let mut headers = Map::new();
                for hdr in &h.headers {
                    headers.insert(hdr.name.clone(), Value::String(hdr.value.clone()));
                }
                map.insert(
                    h.name.clone(),
                    json!({
                        "type": "http",
                        "url": h.url,
                        "headers": Value::Object(headers),
                    }),
                );
            }
            McpServer::Sse(s) => {
                let mut headers = Map::new();
                for hdr in &s.headers {
                    headers.insert(hdr.name.clone(), Value::String(hdr.value.clone()));
                }
                map.insert(
                    s.name.clone(),
                    json!({
                        "type": "sse",
                        "url": s.url,
                        "headers": Value::Object(headers),
                    }),
                );
            }
            _ => {}
        }
    }
    if map.is_empty() {
        return None;
    }
    serde_json::to_string(&json!({ "mcpServers": Value::Object(map) })).ok()
}

/// A `0600` `--mcp-config` file written for a Claude Code session and removed when dropped
/// (pre-audit T18-04: MCP `env` values and `headers` never appear in argv).
#[derive(Debug)]
pub struct McpConfigFile {
    path: PathBuf,
}

impl McpConfigFile {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// `--mcp-config <path>`. Refuses a path that is not valid UTF-8 rather than handing
    /// Claude a `U+FFFD` path whose MCP servers would never load.
    pub fn claude_args(&self) -> io::Result<Vec<String>> {
        let path = self.path.to_str().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "the --mcp-config file path is not valid UTF-8",
            )
        })?;
        Ok(vec!["--mcp-config".to_string(), path.to_string()])
    }

    /// Explicitly remove the secrets file now (idempotent; also called by [`Drop`]).
    pub fn remove(&self) {
        let _ = fs::remove_file(&self.path);
    }
}

impl Drop for McpConfigFile {
    fn drop(&mut self) {
        self.remove();
    }
}

fn cache_config_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(|h| PathBuf::from(h).join("Library/Caches/notvscode/mcp-config"))
}

fn default_config_dir() -> io::Result<PathBuf> {
    cache_config_dir().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "cannot locate app cache dir for MCP config: HOME is not set",
        )
    })
}

/// Write a `0600` `--mcp-config` JSON file in `dir` for `servers`. Returns `Ok(None)` when
/// `servers` is empty.
pub fn write_claude_config_in(
    dir: &Path,
    servers: &[McpServer],
) -> io::Result<Option<McpConfigFile>> {
    if dir.to_str().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the --mcp-config directory path is not valid UTF-8",
        ));
    }
    let Some(json) = claude_config_json(servers) else {
        return Ok(None);
    };
    let path = create_private_file(dir, "json", 0o600, json.as_bytes())?;
    Ok(Some(McpConfigFile { path }))
}

/// Create `dir/mcp-<pid>-<uuid>.<ext>` (a name [`sweep_stale_configs_in`] knows) holding
/// `contents`, new, with `mode`, in a `0700` `dir`.
fn create_private_file(dir: &Path, ext: &str, mode: u32, contents: &[u8]) -> io::Result<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(dir)?;
    }

    let path = dir.join(format!(
        "mcp-{}-{}.{ext}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(mode);
    }
    #[cfg(not(unix))]
    let _ = mode;
    let mut file = opts.open(&path)?;
    let written = file.write_all(contents).and_then(|()| file.flush());
    if let Err(e) = written {
        let _ = fs::remove_file(&path);
        return Err(e);
    }
    Ok(path)
}

/// Write a `0600` `--mcp-config` JSON file in the app's cache dir (`$HOME/Library/Caches/notvscode/mcp-config`).
pub fn write_claude_config(servers: &[McpServer]) -> io::Result<Option<McpConfigFile>> {
    if servers.is_empty() {
        return Ok(None);
    }
    write_claude_config_in(&default_config_dir()?, servers)
}

/// Parse a filename created by this app:
/// - `mcp-<pid>-<uuid>.json` (Claude config, Codex MCP spec) or `.sh` (an earlier build's
///   Codex launcher) -> `Some(Some(pid))`
/// - `mcp-<uuid>.json` (legacy pre-PID format) -> `Some(None)`
/// - anything else -> `None` (never touched by sweep)
fn parse_own_config_name(name: &str) -> Option<Option<u32>> {
    let rest = name.strip_prefix("mcp-")?;
    let (rest, legacy_ok) = match rest.strip_suffix(".json") {
        Some(rest) => (rest, true),
        None => (rest.strip_suffix(".sh")?, false),
    };
    if legacy_ok && uuid::Uuid::parse_str(rest).is_ok() {
        return Some(None);
    }
    let (pid_str, uuid_str) = rest.split_once('-')?;
    let pid: u32 = pid_str.parse().ok()?;
    if uuid::Uuid::parse_str(uuid_str).is_ok() {
        Some(Some(pid))
    } else {
        None
    }
}

#[cfg(unix)]
fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let Ok(pid_t) = libc::pid_t::try_from(pid) else {
        return false;
    };
    // SAFETY: `kill(pid, 0)` sends no signal; it only checks process existence.
    let rc = unsafe { libc::kill(pid_t, 0) };
    if rc == 0 {
        return true;
    }
    io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(not(unix))]
fn is_pid_alive(pid: u32) -> bool {
    pid == std::process::id()
}

/// Remove stale `--mcp-config` files and Codex MCP specs created by this app in `dir`
/// (regular files only, never
/// symlinks, directories, or files whose names do not match this app's format, and never files
/// belonging to a live process).
pub fn sweep_stale_configs_in(dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        // `file_type()` does not follow symlinks; skip directories and symlinks.
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_file() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let Some(owner_pid) = parse_own_config_name(&name) else {
            continue;
        };
        if owner_pid.is_some_and(is_pid_alive) {
            continue;
        }
        if fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Remove stale `--mcp-config` files and Codex MCP specs created by this app in its own
/// cache directory
/// (`$HOME/Library/Caches/notvscode/mcp-config`).
pub fn sweep_stale_configs() -> usize {
    cache_config_dir()
        .map(|dir| sweep_stale_configs_in(&dir))
        .unwrap_or(0)
}

/// Codex MCP launch overrides: `-c` TOML flags, and the spec files they name.
///
/// No MCP `env` value is set on the `codex app-server` process (P7E-C2-F1 F-3): whatever is
/// there reaches Codex itself and every command its shell tool runs. A stdio server with
/// `env` is started through the exec shim ([`crate::mcp_exec`]) instead, which sets that
/// server's values for that server only; no value is ever in argv (pre-audit T18-04).
#[derive(Debug, Default)]
pub struct CodexMcp {
    pub args: Vec<String>,
    /// Kept while the session runs; dropping one removes its file.
    pub specs: Vec<McpSpecFile>,
    pub notices: Vec<String>,
}

/// Where Codex MCP spec files are written, and the shim that runs them
/// (`<shim> --exec-mcp-server <spec>`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpExec {
    pub dir: PathBuf,
    pub shim: PathBuf,
}

impl McpExec {
    /// The app's own: its cache dir and its own binary.
    pub fn app() -> io::Result<McpExec> {
        Ok(McpExec {
            dir: default_config_dir()?,
            shim: std::env::current_exe()?,
        })
    }
}

/// A `0600` JSON spec (`{command, args, env}`) of one stdio MCP server, run by the exec shim,
/// written for a Codex session in the same directory, and with the same lifetime, as Claude
/// Code's `--mcp-config` file ([`McpConfigFile`]): removed when dropped or when the session
/// stops, and swept at startup if the app died.
#[derive(Debug)]
pub struct McpSpecFile {
    path: PathBuf,
}

impl McpSpecFile {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Remove the spec now (idempotent; also called by [`Drop`]).
    pub fn remove(&self) {
        let _ = fs::remove_file(&self.path);
    }
}

impl Drop for McpSpecFile {
    fn drop(&mut self) {
        self.remove();
    }
}

/// The shim's spec for `server`, and notices for the variables it cannot set.
fn exec_spec(server: &McpServerStdio, command: String) -> (McpExecSpec, Vec<String>) {
    let mut notices = Vec::new();
    let mut env = BTreeMap::new();
    for e in &server.env {
        match env_name_refusal(&e.name).or_else(|| env_value_refusal(&e.value)) {
            Some(why) => notices.push(env_not_passed_notice(&server.name, &e.name, why)),
            None => {
                env.insert(e.name.clone(), e.value.clone());
            }
        }
    }
    let spec = McpExecSpec {
        command,
        args: server.args.clone(),
        env,
    };
    (spec, notices)
}

/// User-visible warning (VS Code bundle style, cf. 1.143.0 nls 11504) when an HTTP MCP
/// server's headers are dropped for Codex.
pub fn codex_dropped_headers_notice(server_name: &str) -> String {
    format!(
        "MCP server '{server_name}' was sent to Codex without HTTP headers because Codex does not support MCP HTTP headers."
    )
}

/// `mcp_servers.<key>.command` and `.args` overrides.
fn push_command(out: &mut Vec<String>, key: &str, command: &str, args: &[String]) {
    out.push("-c".into());
    out.push(format!(
        "mcp_servers.{key}.command={}",
        toml_string(command)
    ));
    if !args.is_empty() {
        let list: Vec<String> = args.iter().map(|a| toml_string(a)).collect();
        out.push("-c".into());
        out.push(format!("mcp_servers.{key}.args=[{}]", list.join(",")));
    }
}

/// Build the `-c` overrides for `codex app-server` ([`CodexMcp`]). A stdio server with `env`
/// runs through `exec`'s shim (the app's own when `None`) with a spec file written in its
/// dir. A server whose command cannot be run is skipped, and a variable that cannot be set is
/// left out, HTTP `headers` are dropped and SSE servers skipped, each with a notice.
pub fn codex_args_in(exec: Option<&McpExec>, servers: &[McpServer]) -> io::Result<CodexMcp> {
    let mut out = CodexMcp::default();
    let mut app = None;
    for server in servers {
        match server {
            McpServer::Stdio(s) => {
                let key = toml_key(&s.name);
                let command = s.command.to_string_lossy().into_owned();
                if let Some(why) = command_refusal(&command, &s.args) {
                    out.notices.push(server_not_started_notice(&s.name, why));
                    continue;
                }
                if s.env.is_empty() {
                    push_command(&mut out.args, &key, &command, &s.args);
                    continue;
                }
                let exec = match exec {
                    Some(exec) => exec,
                    None => match &mut app {
                        Some(app) => &*app,
                        None => &*app.insert(McpExec::app()?),
                    },
                };
                let Some(shim_str) = exec.shim.to_str() else {
                    out.notices.push(server_not_started_notice(
                        &s.name,
                        "the app executable path is not valid UTF-8",
                    ));
                    continue;
                };
                if exec.dir.to_str().is_none() {
                    out.notices.push(server_not_started_notice(
                        &s.name,
                        "the MCP config directory path is not valid UTF-8",
                    ));
                    continue;
                }
                let (spec, notices) = exec_spec(s, command);
                out.notices.extend(notices);
                let json = serde_json::to_vec(&spec).map_err(io::Error::other)?;
                let path = create_private_file(&exec.dir, "json", 0o600, &json)?;
                let file = McpSpecFile { path };
                let Some(spec_str) = file.path.to_str() else {
                    out.notices.push(server_not_started_notice(
                        &s.name,
                        "the MCP config file path is not valid UTF-8",
                    ));
                    continue;
                };
                let shim_args = [EXEC_MCP_ARG.to_string(), spec_str.to_string()];
                push_command(&mut out.args, &key, shim_str, &shim_args);
                out.specs.push(file);
            }
            McpServer::Http(h) => {
                let key = toml_key(&h.name);
                out.args.push("-c".into());
                out.args
                    .push(format!("mcp_servers.{key}.url={}", toml_string(&h.url)));
                if !h.headers.is_empty() {
                    out.notices.push(codex_dropped_headers_notice(&h.name));
                }
            }
            McpServer::Sse(s) => {
                out.notices.push(format!(
                    "Codex does not support SSE MCP servers: skipped \"{}\"",
                    s.name
                ));
            }
            _ => {}
        }
    }
    Ok(out)
}

/// [`codex_args_in`] with the app's own shim and cache dir
/// (`$HOME/Library/Caches/notvscode/mcp-config`).
pub fn codex_args(servers: &[McpServer]) -> io::Result<CodexMcp> {
    codex_args_in(None, servers)
}

/// Format a TOML key: bare if non-empty ASCII `[A-Za-z0-9_-]`, otherwise basic-quoted
/// (pre-audit T18-04).
pub fn toml_key(key: &str) -> String {
    if !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        key.to_string()
    } else {
        toml_string(key)
    }
}

/// Format a TOML basic string with standard escapes (`\\`, `\"`, `\n`, `\r`, `\t`, `\b`, `\f`,
/// and `\u00XX` for other control characters).
pub fn toml_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\u{:04X}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn claude_args_never_hands_over_a_lossy_path() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;
        let path = PathBuf::from(OsString::from_vec(b"/nonexistent/mcp-\xff.json".to_vec()));
        let cfg = McpConfigFile { path: path.clone() };
        let err = cfg
            .claude_args()
            .expect_err("non-UTF-8 path must be refused");
        assert!(
            err.to_string().contains("--mcp-config") && err.to_string().contains("not valid UTF-8"),
            "unclear refusal message: {err}"
        );
    }
}
