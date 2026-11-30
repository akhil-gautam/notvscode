//! MCP server definitions loaded from user and workspace `mcp.json` files (`{ servers, inputs }`),
//! gated by workspace trust, and converted into ACP [`McpServer`] wire values.
//!
//! Follows VS Code 1.143.0 `fromUserMcpServers` / `fromWorkspaceFolderMcpServers` (WB 4982412,
//! 4983838): only the top-level `servers` map is read (pre-audit T17-01). No file watcher is
//! installed; configs are read when a session starts (pre-audit T17-05). Workspace entries
//! override user entries of the same name (pre-audit T17-06).
use nv_acp::schema::v1::{
    EnvVariable, HttpHeader, McpServer, McpServerHttp, McpServerSse, McpServerStdio,
};
use serde_json::{Map, Value};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

/// VS Code 1.143.0 nls 21947 (`vs/workbench/contrib/mcp/common/mcpRegistry`, `runTrust`;
/// 1.141.0 nls 20398; WB 16043617).
pub const MCP_WORKSPACE_TRUST_MESSAGE: &str =
    "This MCP server definition is defined in your workspace files.";

/// One parsed MCP server definition from `mcp.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McpDef {
    Stdio {
        name: String,
        command: String,
        args: Vec<String>,
        env: Vec<(String, String)>,
    },
    Http {
        name: String,
        url: String,
        headers: Vec<(String, String)>,
    },
    Sse {
        name: String,
        url: String,
        headers: Vec<(String, String)>,
    },
}

impl McpDef {
    pub fn name(&self) -> &str {
        match self {
            McpDef::Stdio { name, .. } | McpDef::Http { name, .. } | McpDef::Sse { name, .. } => {
                name
            }
        }
    }

    fn set_name(&mut self, new_name: String) {
        match self {
            McpDef::Stdio { name, .. } | McpDef::Http { name, .. } | McpDef::Sse { name, .. } => {
                *name = new_name;
            }
        }
    }
}

/// The result of loading user and workspace `mcp.json` files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct McpLoad {
    pub servers: Vec<McpDef>,
    pub notices: Vec<String>,
    /// True when at least one workspace `.vscode/mcp.json` defines servers while `trusted` is
    /// `false`, so the caller should request workspace trust with [`MCP_WORKSPACE_TRUST_MESSAGE`].
    pub trust_required: bool,
}

/// `<home>/Library/Application Support/notvscode/mcp.json`, beside `settings.json`.
pub fn user_config_path(home: &Path) -> PathBuf {
    home.join("Library/Application Support/notvscode/mcp.json")
}

/// `<folder>/.vscode/mcp.json`, as in VS Code.
pub fn workspace_config_path(folder: &Path) -> PathBuf {
    folder.join(".vscode").join("mcp.json")
}

/// Reads the user file always, and each workspace folder's file only when `trusted`.
/// A workspace entry replaces a user entry of the same name.
pub fn load(
    user: Option<&Path>,
    workspace_folders: &[PathBuf],
    trusted: bool,
    env: &dyn Fn(&str) -> Option<String>,
) -> McpLoad {
    let mut entries: Vec<(String, McpDef)> = Vec::new();
    let mut notices = Vec::new();
    let mut trust_required = false;

    if let Some(path) = user {
        let ws = workspace_folders.first().map(PathBuf::as_path);
        load_file(path, ws, env, &mut entries, &mut notices);
    }

    for folder in workspace_folders {
        let path = workspace_config_path(folder);
        if trusted {
            load_file(&path, Some(folder), env, &mut entries, &mut notices);
        } else if untrusted_file_has_servers(&path) {
            trust_required = true;
            notices.push(format!(
                "Workspace MCP servers in {} were not started because the workspace is not trusted.",
                path.display()
            ));
        }
    }

    let servers = finalize_names(entries);
    McpLoad {
        servers,
        notices,
        trust_required,
    }
}

/// Filters [`McpDef`]s before sending them to a Codex session, with a user-visible notice for
/// each change: drops HTTP headers (which Codex does not accept), and what the exec shim
/// that starts a stdio server cannot pass exactly: a server whose command is empty or holds
/// a NUL (or one of whose args does), and a variable whose name is not
/// `[A-Za-z_][A-Za-z0-9_]*` or whose value holds a NUL. Stdio servers keep the rest of their
/// `env`: the Codex bridge sets each server's values for that server only, through the shim,
/// never on Codex's process (P7E-C2-F1 F-3, I-1). Idempotent.
pub fn filter_for_codex(defs: &[McpDef]) -> (Vec<McpDef>, Vec<String>) {
    use nv_adapters::mcp_exec::{
        command_refusal, env_name_refusal, env_not_passed_notice, env_value_refusal,
        server_not_started_notice,
    };
    let mut notices = Vec::new();
    let filtered = defs
        .iter()
        .cloned()
        .filter_map(|def| match def {
            McpDef::Http { name, url, headers } => {
                if !headers.is_empty() {
                    notices.push(nv_adapters::mcp_args::codex_dropped_headers_notice(&name));
                }
                Some(McpDef::Http {
                    name,
                    url,
                    headers: Vec::new(),
                })
            }
            McpDef::Stdio {
                name,
                command,
                args,
                env,
            } => {
                if let Some(why) = command_refusal(&command, &args) {
                    notices.push(server_not_started_notice(&name, why));
                    return None;
                }
                let env = env
                    .into_iter()
                    .filter(
                        |(k, v)| match env_name_refusal(k).or_else(|| env_value_refusal(v)) {
                            Some(why) => {
                                notices.push(env_not_passed_notice(&name, k, why));
                                false
                            }
                            None => true,
                        },
                    )
                    .collect();
                Some(McpDef::Stdio {
                    name,
                    command,
                    args,
                    env,
                })
            }
            other => Some(other),
        })
        .collect();
    (filtered, notices)
}

/// Converts [`McpDef`]s to ACP [`McpServer`] values, filtering HTTP and SSE servers by the
/// agent's advertised `mcp_capabilities`.
pub fn to_acp(
    servers: &[McpDef],
    agent_name: &str,
    http: bool,
    sse: bool,
) -> (Vec<McpServer>, Vec<String>) {
    let agent = if agent_name.is_empty() {
        "This agent"
    } else {
        agent_name
    };
    let mut out = Vec::with_capacity(servers.len());
    let mut notices = Vec::new();
    for def in servers {
        match def {
            McpDef::Stdio {
                name,
                command,
                args,
                env,
            } => {
                let env_vars = env
                    .iter()
                    .map(|(k, v)| EnvVariable::new(k.clone(), v.clone()))
                    .collect();
                out.push(McpServer::Stdio(
                    McpServerStdio::new(name.clone(), PathBuf::from(command))
                        .args(args.clone())
                        .env(env_vars),
                ));
            }
            McpDef::Http { name, url, headers } => {
                if http {
                    let hdrs = headers
                        .iter()
                        .map(|(k, v)| HttpHeader::new(k.clone(), v.clone()))
                        .collect();
                    out.push(McpServer::Http(
                        McpServerHttp::new(name.clone(), url.clone()).headers(hdrs),
                    ));
                } else {
                    notices.push(format!(
                        "{agent} does not support http MCP servers: skipped \"{name}\""
                    ));
                }
            }
            McpDef::Sse { name, url, headers } => {
                if sse {
                    let hdrs = headers
                        .iter()
                        .map(|(k, v)| HttpHeader::new(k.clone(), v.clone()))
                        .collect();
                    out.push(McpServer::Sse(
                        McpServerSse::new(name.clone(), url.clone()).headers(hdrs),
                    ));
                } else {
                    notices.push(format!(
                        "{agent} does not support sse MCP servers: skipped \"{name}\""
                    ));
                }
            }
        }
    }
    (out, notices)
}

fn read_json_object(path: &Path) -> Result<Option<Map<String, Value>>, String> {
    let raw = match fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(format!(
                "MCP file {} could not be read: {e}",
                path.display()
            ));
        }
    };
    let stripped = nv_jsonc::strip_comments(&raw);
    let val: Value = serde_json::from_str(&stripped)
        .map_err(|e| format!("MCP file {} is not valid JSON: {e}", path.display()))?;
    Ok(val.as_object().cloned())
}

fn untrusted_file_has_servers(path: &Path) -> bool {
    let Ok(Some(root)) = read_json_object(path) else {
        return false;
    };
    root.get("servers")
        .and_then(Value::as_object)
        .is_some_and(|m| !m.is_empty())
}

fn load_file(
    path: &Path,
    workspace_folder: Option<&Path>,
    env: &dyn Fn(&str) -> Option<String>,
    entries: &mut Vec<(String, McpDef)>,
    notices: &mut Vec<String>,
) {
    let root = match read_json_object(path) {
        Ok(Some(obj)) => obj,
        Ok(None) => return,
        Err(msg) => {
            notices.push(msg);
            return;
        }
    };
    // Pre-audit T17-01: read only `servers` from `{ servers, inputs, sandbox }`.
    let Some(servers) = root.get("servers").and_then(Value::as_object) else {
        return;
    };
    for (raw_name, val) in servers {
        match parse_entry(raw_name, val, workspace_folder, env) {
            Ok(def) => {
                if let Some(existing) = entries.iter_mut().find(|(k, _)| k == raw_name) {
                    existing.1 = def;
                } else {
                    entries.push((raw_name.clone(), def));
                }
            }
            Err(notice) => notices.push(notice),
        }
    }
}

fn parse_entry(
    raw_name: &str,
    val: &Value,
    workspace_folder: Option<&Path>,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<McpDef, String> {
    let skip = |reason: &str| format!("Skipped MCP server \"{raw_name}\": {reason}");
    let Some(obj) = val.as_object() else {
        return Err(skip("it has neither a command nor a url"));
    };
    if obj.get("envFile").is_some_and(|v| !v.is_null()) {
        return Err(skip("envFile is not supported"));
    }
    // Pre-audit T17-03: ACP `McpServerStdio` has no `cwd` field.
    if obj
        .get("cwd")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty())
    {
        return Err(skip("cwd is not supported"));
    }

    let ty = obj.get("type").and_then(Value::as_str);
    let transport = obj.get("transport").and_then(Value::as_str);
    let command = obj
        .get("command")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let url = obj
        .get("url")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());

    if ty == Some("ws") {
        return Err(skip("the \"ws\" transport is not supported"));
    }

    let exp = |s: &str| {
        expand_vars(s, workspace_folder, env)
            .map_err(|()| skip("it needs an input prompt (${input:...})"))
    };

    if ty == Some("stdio") || (ty.is_none() && command.is_some()) {
        let Some(cmd) = command else {
            return Err(skip("it has neither a command nor a url"));
        };
        let mut command = exp(cmd)?;
        command = expand_tilde(command, env);

        let mut args = Vec::new();
        if let Some(arr) = obj.get("args").and_then(Value::as_array) {
            for item in arr {
                if let Some(s) = item.as_str() {
                    args.push(exp(s)?);
                }
            }
        }

        let mut env_pairs = Vec::new();
        if let Some(map) = obj.get("env").and_then(Value::as_object) {
            for (k, v) in map {
                let raw_v = match v {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    // `null` is "unset" in VS Code and dropped here.
                    _ => continue,
                };
                env_pairs.push((k.clone(), exp(&raw_v)?));
            }
        }

        return Ok(McpDef::Stdio {
            name: raw_name.to_string(),
            command,
            args,
            env: env_pairs,
        });
    }

    if matches!(ty, Some("http" | "streamable-http" | "sse")) || (ty.is_none() && url.is_some()) {
        let Some(raw_url) = url else {
            return Err(skip("it has neither a command nor a url"));
        };
        let url = exp(raw_url)?;
        let mut headers = Vec::new();
        if let Some(map) = obj.get("headers").and_then(Value::as_object) {
            for (k, v) in map {
                if let Some(s) = v.as_str() {
                    headers.push((k.clone(), exp(s)?));
                }
            }
        }
        return if ty == Some("sse") || transport == Some("sse") {
            Ok(McpDef::Sse {
                name: raw_name.to_string(),
                url,
                headers,
            })
        } else {
            Ok(McpDef::Http {
                name: raw_name.to_string(),
                url,
                headers,
            })
        };
    }

    Err(skip("it has neither a command nor a url"))
}

fn expand_tilde(command: String, env: &dyn Fn(&str) -> Option<String>) -> String {
    if command == "~" {
        return env("HOME").unwrap_or(command);
    }
    if let Some(rest) = command.strip_prefix("~/")
        && let Some(home) = env("HOME")
    {
        return format!("{}/{rest}", home.trim_end_matches('/'));
    }
    command
}

/// Expands `${workspaceFolder}` and `${env:NAME}`. Returns `Err(())` if `${input:...}` is
/// present (VS Code prompts interactively for inputs; we skip the server with a notice).
fn expand_vars(
    input: &str,
    workspace_folder: Option<&Path>,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<String, ()> {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            return Ok(out);
        };
        let expr = &after[..end];
        if expr == "workspaceFolder" {
            if let Some(ws) = workspace_folder {
                out.push_str(&ws.to_string_lossy());
            }
        } else if let Some(var) = expr.strip_prefix("env:") {
            if let Some(val) = env(var) {
                out.push_str(&val);
            }
        } else if expr.starts_with("input:") {
            return Err(());
        } else {
            out.push_str("${");
            out.push_str(expr);
            out.push('}');
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn sanitize_name(raw: &str) -> String {
    if raw.is_empty() {
        return "_".to_string();
    }
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn finalize_names(entries: Vec<(String, McpDef)>) -> Vec<McpDef> {
    let mut used = HashSet::new();
    let mut out = Vec::with_capacity(entries.len());
    for (_, mut def) in entries {
        let base = sanitize_name(def.name());
        let final_name = if used.insert(base.clone()) {
            base
        } else {
            let mut n = 2usize;
            loop {
                let candidate = format!("{base}_{n}");
                if used.insert(candidate.clone()) {
                    break candidate;
                }
                n += 1;
            }
        };
        def.set_name(final_name);
        out.push(def);
    }
    out
}
