//! Translating ACP [`McpServer`] definitions into bridge launch configuration for Claude Code
//! and Codex without exposing MCP `env` values or `headers` in process argv (pre-audit T18-04).
use agent_client_protocol_schema::v1::McpServer;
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
        "mcp-{}-{}.json",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&path)?;
    file.write_all(json.as_bytes())?;
    file.flush()?;
    Ok(Some(McpConfigFile { path }))
}

/// Write a `0600` `--mcp-config` JSON file in the app's cache dir (`$HOME/Library/Caches/notvscode/mcp-config`).
pub fn write_claude_config(servers: &[McpServer]) -> io::Result<Option<McpConfigFile>> {
    write_claude_config_in(&default_config_dir(), servers)
}

/// Parse a filename created by this app:
/// - `mcp-<pid>-<uuid>.json` -> `Some(Some(pid))`
/// - `mcp-<uuid>.json` (legacy pre-PID format) -> `Some(None)`
/// - anything else -> `None` (never touched by sweep)
fn parse_own_config_name(name: &str) -> Option<Option<u32>> {
    let rest = name.strip_prefix("mcp-")?.strip_suffix(".json")?;
    if uuid::Uuid::parse_str(rest).is_ok() {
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

/// Remove stale `--mcp-config` files created by this app in `dir` (regular files only, never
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

/// Remove stale `--mcp-config` files created by this app in its own cache directory
/// (`$HOME/Library/Caches/notvscode/mcp-config`).
pub fn sweep_stale_configs() -> usize {
    cache_config_dir()
        .map(|dir| sweep_stale_configs_in(&dir))
        .unwrap_or(0)
}

/// Codex MCP launch overrides: `-c` TOML flags plus child process environment variables.
/// Secret `env` values go only in `env` (referenced by name via `env_vars`), never in `args`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodexMcp {
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub notices: Vec<String>,
}

/// Keys that MCP server configs may never set on the Codex child process (`PATH`, `HOME`,
/// `OPENAI_API_KEY`, `CODEX_*`, matched ASCII case-insensitively).
pub fn is_codex_reserved_env_key(key: &str) -> bool {
    key.eq_ignore_ascii_case("PATH")
        || key.eq_ignore_ascii_case("HOME")
        || key.eq_ignore_ascii_case("OPENAI_API_KEY")
        || (key.len() >= 6 && key[..6].eq_ignore_ascii_case("CODEX_"))
}

/// True when `key` is reserved for Codex or owned by the agent's own configured env.
pub fn is_codex_blocked_env_key(key: &str, agent_env_keys: &[String]) -> bool {
    is_codex_reserved_env_key(key) || agent_env_keys.iter().any(|k| k == key)
}

/// Inspect `(server_name, env_key, env_value)` tuples across all Codex stdio MCP servers and
/// return `(conflicting_keys, notices)`. Reserved/agent keys and keys whose values differ
/// across servers are never passed to Codex.
pub fn plan_codex_env<'a>(
    entries: impl IntoIterator<Item = (&'a str, &'a str, &'a str)>,
    agent_env_keys: &[String],
) -> (std::collections::HashSet<String>, Vec<String>) {
    use std::collections::{BTreeMap, HashSet};

    let mut notices = Vec::new();
    let mut noted_reserved: HashSet<(String, String)> = HashSet::new();
    // key -> (servers setting it, Some(value) if all values agree or None on conflict)
    let mut seen: BTreeMap<String, (Vec<String>, Option<String>)> = BTreeMap::new();

    for (server, key, value) in entries {
        if is_codex_blocked_env_key(key, agent_env_keys) {
            if noted_reserved.insert((server.to_string(), key.to_string())) {
                notices.push(format!(
                    "MCP server '{server}' environment variable '{key}' was not passed to Codex because it is reserved for the agent."
                ));
            }
            continue;
        }
        match seen.get_mut(key) {
            None => {
                seen.insert(
                    key.to_string(),
                    (vec![server.to_string()], Some(value.to_string())),
                );
            }
            Some((servers, existing)) => {
                if !servers.iter().any(|s| s == server) {
                    servers.push(server.to_string());
                }
                if existing.as_deref() != Some(value) {
                    *existing = None;
                }
            }
        }
    }

    let mut conflicts = HashSet::new();
    for (key, (servers, val)) in seen {
        if val.is_none() {
            let names = servers
                .iter()
                .map(|s| format!("'{s}'"))
                .collect::<Vec<_>>()
                .join(", ");
            notices.push(format!(
                "MCP environment variable '{key}' was not passed to Codex because servers {names} set different values for it."
            ));
            conflicts.insert(key);
        }
    }
    (conflicts, notices)
}

/// User-visible warning (VS Code bundle style, cf. 1.143.0 nls 11504) when an HTTP MCP
/// server's headers are dropped for Codex.
pub fn codex_dropped_headers_notice(server_name: &str) -> String {
    format!(
        "MCP server '{server_name}' was sent to Codex without HTTP headers because Codex does not support MCP HTTP headers."
    )
}

/// Build `-c` overrides and child environment variables for `codex app-server`.
///
/// Safety (pre-audit T18-04):
/// - Stdio `env` values are passed in [`CodexMcp::env`] and referenced by variable name only
///   via `mcp_servers.<name>.env_vars=[...]`, so no secret value ever appears in argv.
/// - Reserved/agent keys (`PATH`, `HOME`, `OPENAI_API_KEY`, `CODEX_*`, and `agent_env_keys`)
///   and keys set to different values by different servers are omitted for all servers with
///   user-visible notices.
/// - HTTP `headers` are dropped with a notice (no header values in argv).
/// - SSE servers are skipped with a notice.
pub fn codex_args(servers: &[McpServer]) -> CodexMcp {
    codex_args_for_agent(servers, &[])
}

/// [`codex_args`] with the agent's own configured environment keys protected from override.
pub fn codex_args_for_agent(servers: &[McpServer], agent_env_keys: &[String]) -> CodexMcp {
    use std::collections::HashSet;

    let (conflicts, env_notices) = plan_codex_env(
        servers.iter().flat_map(|server| match server {
            McpServer::Stdio(s) => s
                .env
                .iter()
                .map(|e| (s.name.as_str(), e.name.as_str(), e.value.as_str()))
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        }),
        agent_env_keys,
    );

    let mut out = CodexMcp {
        notices: env_notices,
        ..CodexMcp::default()
    };
    let mut emitted_env: HashSet<String> = HashSet::new();

    for server in servers {
        match server {
            McpServer::Stdio(s) => {
                let key = toml_key(&s.name);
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
                let mut server_seen: HashSet<&str> = HashSet::new();
                let kept: Vec<_> = s
                    .env
                    .iter()
                    .filter(|e| {
                        !is_codex_blocked_env_key(&e.name, agent_env_keys)
                            && !conflicts.contains(&e.name)
                            && server_seen.insert(e.name.as_str())
                    })
                    .collect();
                if !kept.is_empty() {
                    let names: Vec<String> = kept.iter().map(|e| toml_string(&e.name)).collect();
                    out.args.push("-c".into());
                    out.args
                        .push(format!("mcp_servers.{key}.env_vars=[{}]", names.join(",")));
                    for e in kept {
                        if emitted_env.insert(e.name.clone()) {
                            out.env.push((e.name.clone(), e.value.clone()));
                        }
                    }
                }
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
    out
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
