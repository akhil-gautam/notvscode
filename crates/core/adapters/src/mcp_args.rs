//! Translating ACP [`McpServer`] definitions into bridge launch configuration for Claude Code
//! and Codex without exposing MCP `env` values or `headers` in process argv (pre-audit T18-04).
use agent_client_protocol_schema::v1::{McpServer, McpServerStdio};
use serde_json::{Map, Value, json};
use std::{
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

    pub fn claude_args(&self) -> Vec<String> {
        vec![
            "--mcp-config".to_string(),
            self.path.to_string_lossy().into_owned(),
        ]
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
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Caches/notvscode/mcp-config"))
}

fn default_config_dir() -> PathBuf {
    cache_config_dir().unwrap_or_else(|| std::env::temp_dir().join("notvscode-mcp-config"))
}

/// Write a `0600` `--mcp-config` JSON file in `dir` for `servers`. Returns `Ok(None)` when
/// `servers` is empty.
pub fn write_claude_config_in(
    dir: &Path,
    servers: &[McpServer],
) -> io::Result<Option<McpConfigFile>> {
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
    write_claude_config_in(&default_config_dir(), servers)
}

/// Parse a filename created by this app:
/// - `mcp-<pid>-<uuid>.json` (Claude config) or `.sh` (Codex launcher) -> `Some(Some(pid))`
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

/// Remove stale `--mcp-config` files and Codex MCP launchers created by this app in `dir`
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

/// Remove stale `--mcp-config` files and Codex MCP launchers created by this app in its own
/// cache directory
/// (`$HOME/Library/Caches/notvscode/mcp-config`).
pub fn sweep_stale_configs() -> usize {
    cache_config_dir()
        .map(|dir| sweep_stale_configs_in(&dir))
        .unwrap_or(0)
}

/// Codex MCP launch overrides: `-c` TOML flags, and the launchers they name.
///
/// No MCP `env` value is set on the `codex app-server` process (P7E-C2-F1 F-3): whatever is
/// there reaches Codex itself and every command its shell tool runs. A stdio server with
/// `env` is started through its own [`McpLauncher`] instead, which sets that server's values
/// for that server only; no value is ever in argv (pre-audit T18-04).
#[derive(Debug, Default)]
pub struct CodexMcp {
    pub args: Vec<String>,
    /// Kept while the session runs; dropping one removes its file.
    pub launchers: Vec<McpLauncher>,
    pub notices: Vec<String>,
}

/// A `0700` shell script that exports one stdio MCP server's `env` and execs the server,
/// written for a Codex session in the same directory, and with the same lifetime, as Claude
/// Code's `--mcp-config` file ([`McpConfigFile`]): removed when dropped or when the session
/// stops, and swept at startup if the app died.
#[derive(Debug)]
pub struct McpLauncher {
    path: PathBuf,
}

impl McpLauncher {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Remove the script now (idempotent; also called by [`Drop`]).
    pub fn remove(&self) {
        let _ = fs::remove_file(&self.path);
    }
}

impl Drop for McpLauncher {
    fn drop(&mut self) {
        self.remove();
    }
}

/// A name `export` takes (POSIX: letters, digits and `_`, not starting with a digit).
fn is_shell_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// `s` as one single-quoted shell word.
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The launcher script for `server`, and notices for the variables it cannot set.
fn launcher_script(server: &McpServerStdio) -> (String, Vec<String>) {
    let mut script = String::from("#!/bin/sh\n");
    let mut notices = Vec::new();
    for e in &server.env {
        let why = if !is_shell_name(&e.name) {
            "it is not a valid variable name"
        } else if e.value.contains('\0') {
            "its value contains a NUL character"
        } else {
            script.push_str(&format!("export {}={}\n", e.name, shell_quote(&e.value)));
            continue;
        };
        notices.push(format!(
            "MCP server '{}' environment variable '{}' was not passed because {why}.",
            server.name, e.name
        ));
    }
    script.push_str("exec ");
    script.push_str(&shell_quote(&server.command.to_string_lossy()));
    for arg in &server.args {
        script.push(' ');
        script.push_str(&shell_quote(arg));
    }
    script.push('\n');
    (script, notices)
}

/// User-visible warning (VS Code bundle style, cf. 1.143.0 nls 11504) when an HTTP MCP
/// server's headers are dropped for Codex.
pub fn codex_dropped_headers_notice(server_name: &str) -> String {
    format!(
        "MCP server '{server_name}' was sent to Codex without HTTP headers because Codex does not support MCP HTTP headers."
    )
}

/// Build the `-c` overrides for `codex app-server`, writing a launcher in `dir` for each
/// stdio server with `env` ([`CodexMcp`]). HTTP `headers` are dropped and SSE servers
/// skipped, each with a notice.
pub fn codex_args_in(dir: &Path, servers: &[McpServer]) -> io::Result<CodexMcp> {
    let mut out = CodexMcp::default();
    for server in servers {
        match server {
            McpServer::Stdio(s) => {
                let key = toml_key(&s.name);
                if s.env.is_empty() {
                    out.args.push("-c".into());
                    out.args.push(format!(
                        "mcp_servers.{key}.command={}",
                        toml_string(&s.command.to_string_lossy())
                    ));
                    if !s.args.is_empty() {
                        let list: Vec<String> = s.args.iter().map(|a| toml_string(a)).collect();
                        out.args.push("-c".into());
                        out.args
                            .push(format!("mcp_servers.{key}.args=[{}]", list.join(",")));
                    }
                    continue;
                }
                let (script, notices) = launcher_script(s);
                out.notices.extend(notices);
                let path = create_private_file(dir, "sh", 0o700, script.as_bytes())?;
                let launcher = McpLauncher { path };
                out.args.push("-c".into());
                out.args.push(format!(
                    "mcp_servers.{key}.command={}",
                    toml_string(&launcher.path.to_string_lossy())
                ));
                out.launchers.push(launcher);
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

/// [`codex_args_in`] the app's cache dir (`$HOME/Library/Caches/notvscode/mcp-config`).
pub fn codex_args(servers: &[McpServer]) -> io::Result<CodexMcp> {
    codex_args_in(&default_config_dir(), servers)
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
