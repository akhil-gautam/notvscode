use crate::{process::probe_version, search::SearchPath};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::Duration,
};

/// How notvscode talks to an agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    /// Agent Client Protocol: JSON-RPC over stdio.
    Acp,
    /// Claude Code's `--output-format stream-json` print mode.
    ClaudeStreamJson,
    /// `codex app-server` JSON-RPC.
    CodexAppServer,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentSpec {
    pub id: String,
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub protocol: Protocol,
    /// Shipped with notvscode (as opposed to from `agents.json`).
    pub builtin: bool,
}

impl AgentSpec {
    fn builtin(id: &str, name: &str, command: &str, args: &[&str], protocol: Protocol) -> Self {
        AgentSpec {
            id: id.into(),
            name: name.into(),
            command: command.into(),
            args: args.iter().map(|a| a.to_string()).collect(),
            env: BTreeMap::new(),
            protocol,
            builtin: true,
        }
    }

    /// The CLIs that start this builtin agent another way: its ACP adapters (Zed's
    /// `claude-code-acp`, …). Only the test fuse reads them; a custom agent has none.
    pub fn adapters(&self) -> &'static [&'static str] {
        if !self.builtin {
            return &[];
        }
        BUILTIN_ADAPTERS
            .iter()
            .find(|(id, _)| *id == self.id)
            .map_or(&[], |(_, adapters)| *adapters)
    }

    /// The command that starts this agent from `binary`, working in `cwd`, with `path_var` as
    /// its `PATH`. The environment is the login shell's (the user's own variables, such as
    /// the key an agent signs in with, as in a terminal tab), then `PATH`, then the spec's.
    pub fn command(&self, binary: &Path, cwd: &Path, path_var: &str) -> Command {
        let mut cmd = nv_shell_env::agent_fuse::agent_command(binary);
        nv_shell_env::apply(&mut cmd);
        cmd.args(&self.args).current_dir(cwd).env("PATH", path_var);
        for (k, v) in &self.env {
            cmd.env(k, v);
        }
        cmd
    }
}

/// The ACP adapter CLIs of the builtin agents, by agent id: `@zed-industries/claude-code-acp`
/// (renamed `claude-agent-acp`) and `@zed-industries/codex-acp`. Gemini CLI and OpenCode speak
/// ACP themselves.
const BUILTIN_ADAPTERS: &[(&str, &[&str])] = &[
    ("claude", &["claude-code-acp", "claude-agent-acp"]),
    ("codex", &["codex-acp"]),
];

/// The popular agents of the ACP registry (<https://agentclientprotocol.com/get-started/registry>,
/// read 2026-12-30) that speak ACP themselves: id, name, the program its own installer puts on
/// the `PATH`, the arguments that make it an ACP agent, its page. The user's installed program
/// runs directly: no `npx`, whose Node process stays beside each agent.
///
/// Left out: agents whose program shares its name with an unrelated tool (`bob`, `nova`,
/// `pool`, `cortex`, `duo`), and the registry's wrappers for Claude Code and Codex, which
/// notvscode drives in process. `agents.json` adds any other.
const ACP_AGENTS: &[(&str, &str, &str, &[&str], &str)] = &[
    (
        "gemini",
        "Gemini CLI",
        "gemini",
        &["--acp"],
        "https://geminicli.com",
    ),
    (
        "opencode",
        "OpenCode",
        "opencode",
        &["acp"],
        "https://opencode.ai",
    ),
    (
        "copilot",
        "GitHub Copilot",
        "copilot",
        &["--acp"],
        "https://github.com/features/copilot/cli/",
    ),
    (
        "cursor",
        "Cursor",
        "cursor-agent",
        &["acp"],
        "https://cursor.com/docs/cli/acp",
    ),
    // Not the registry's `--process-per-session`: a chat has its own process already, and the
    // flag adds a worker to it.
    (
        "antigravity",
        "Google Antigravity",
        "agy",
        &["acp"],
        "https://antigravity.google/docs/ide/extensions",
    ),
    (
        "kimi",
        "Kimi Code",
        "kimi",
        &["acp"],
        "https://moonshotai.github.io/kimi-code/",
    ),
    (
        "goose",
        "goose",
        "goose",
        &["acp"],
        "https://block.github.io/goose/",
    ),
    (
        "qwen",
        "Qwen Code",
        "qwen",
        &["--acp"],
        "https://qwenlm.github.io/qwen-code-docs/en/users/overview",
    ),
    (
        "cline",
        "Cline",
        "cline",
        &["--acp"],
        "https://cline.bot/cli",
    ),
    ("kilo", "Kilo", "kilo", &["acp"], "https://kilo.ai/"),
    (
        "amp",
        "Amp",
        "amp-acp",
        &[],
        "https://github.com/tao12345666333/amp-acp",
    ),
    (
        "droid",
        "Factory Droid",
        "droid",
        &["exec", "--output-format", "acp-daemon"],
        "https://factory.ai/product/cli",
    ),
    (
        "auggie",
        "Auggie CLI",
        "auggie",
        &["--acp"],
        "https://www.augmentcode.com/",
    ),
    (
        "kiro",
        "Kiro CLI",
        "kiro-cli",
        &["acp"],
        "https://kiro.dev/docs/cli/acp/",
    ),
    (
        "mistral-vibe",
        "Mistral Vibe",
        "vibe-acp",
        &[],
        "https://mistral.ai/products/vibe",
    ),
    (
        "grok",
        "Grok Build",
        "grok",
        &["agent", "stdio"],
        "https://x.ai/cli",
    ),
    (
        "devin",
        "Devin",
        "devin",
        &["acp"],
        "https://docs.devin.ai/cli",
    ),
    (
        "junie",
        "Junie",
        "junie",
        &["--acp=true"],
        "https://junie.jetbrains.com",
    ),
    (
        "qoder",
        "Qoder CLI",
        "qodercli",
        &["--acp"],
        "https://qoder.com",
    ),
    (
        "codebuddy",
        "Codebuddy Code",
        "codebuddy",
        &["--acp"],
        "https://www.codebuddy.cn/cli/",
    ),
    (
        "pi",
        "pi",
        "pi-acp",
        &[],
        "https://github.com/svkozak/pi-acp",
    ),
];

/// The variables the registry sets for an agent: no self-update under a running session.
const ACP_ENV: &[(&str, &str, &str)] = &[
    ("auggie", "AUGMENT_DISABLE_AUTO_UPDATE", "1"),
    ("droid", "DROID_DISABLE_AUTO_UPDATE", "true"),
    ("droid", "FACTORY_DROID_AUTO_UPDATE_ENABLED", "false"),
];

/// The agents notvscode knows out of the box: Claude Code and Codex, driven through their own
/// machine interfaces, and [`ACP_AGENTS`].
pub fn builtin_agents() -> Vec<AgentSpec> {
    let mut agents = vec![
        AgentSpec::builtin(
            "claude",
            "Claude Code",
            "claude",
            &[],
            Protocol::ClaudeStreamJson,
        ),
        AgentSpec::builtin(
            "codex",
            "Codex",
            "codex",
            &["app-server"],
            Protocol::CodexAppServer,
        ),
    ];
    for (id, name, command, args, _) in ACP_AGENTS {
        let mut spec = AgentSpec::builtin(id, name, command, args, Protocol::Acp);
        for (_, key, value) in ACP_ENV.iter().filter(|(agent, ..)| agent == id) {
            spec.env.insert(key.to_string(), value.to_string());
        }
        agents.push(spec);
    }
    agents
}

/// The page of the builtin agent `id` that says how to install it.
pub fn install_page(id: &str) -> Option<&'static str> {
    match id {
        "claude" => Some("https://code.claude.com/docs/en/setup"),
        "codex" => Some("https://developers.openai.com/codex/cli"),
        _ => ACP_AGENTS
            .iter()
            .find(|(agent, ..)| *agent == id)
            .map(|(.., page)| *page),
    }
}

/// `~/Library/Application Support/notvscode/agents.json`.
pub fn agents_config_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Application Support/notvscode/agents.json"))
}

/// One `agents.json` entry. Every field is optional so an entry for a built-in id can change
/// just its command or arguments.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigEntry {
    name: Option<String>,
    command: Option<String>,
    args: Option<Vec<String>>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    protocol: Option<Protocol>,
    #[serde(default)]
    disabled: bool,
}

/// An agent and where (whether) it is installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detected {
    pub spec: AgentSpec,
    pub binary: Option<PathBuf>,
    pub version: Option<String>,
}

impl Detected {
    pub fn installed(&self) -> bool {
        self.binary.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registry {
    pub agents: Vec<AgentSpec>,
}

impl Default for Registry {
    fn default() -> Self {
        Registry {
            agents: builtin_agents(),
        }
    }
}

impl Registry {
    /// The built-ins overlaid with `agents.json` (JSONC). A missing file is no error; a bad
    /// file or entry is reported in the returned warnings and otherwise ignored.
    pub fn load(config: Option<&Path>) -> (Registry, Vec<String>) {
        let mut registry = Registry::default();
        let mut warnings = Vec::new();
        let Some(path) = config else {
            return (registry, warnings);
        };
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (registry, warnings),
            Err(e) => {
                warnings.push(format!("{}: {e}", path.display()));
                return (registry, warnings);
            }
        };
        registry.apply_config(&text, &mut warnings);
        for w in &warnings {
            tracing::warn!("agents.json: {w}");
        }
        (registry, warnings)
    }

    /// Overlay `agents.json` text: `{ "<id>": { "name", "command", "args", "env",
    /// "protocol", "disabled" } }`.
    pub fn apply_config(&mut self, text: &str, warnings: &mut Vec<String>) {
        let value: serde_json::Value = match serde_json::from_str(&nv_jsonc::strip_comments(text)) {
            Ok(v) => v,
            Err(e) => {
                warnings.push(format!("not valid JSON: {e}"));
                return;
            }
        };
        let serde_json::Value::Object(entries) = value else {
            warnings.push("expected an object of agents by id".into());
            return;
        };
        for (id, entry) in entries {
            let entry: ConfigEntry = match serde_json::from_value(entry) {
                Ok(e) => e,
                Err(e) => {
                    warnings.push(format!("{id}: {e}"));
                    continue;
                }
            };
            let existing = self.agents.iter().position(|a| a.id == id);
            if entry.disabled {
                if let Some(i) = existing {
                    self.agents.remove(i);
                }
                continue;
            }
            match existing {
                Some(i) => {
                    let a = &mut self.agents[i];
                    if let Some(v) = entry.name {
                        a.name = v;
                    }
                    if let Some(v) = entry.command {
                        a.command = v;
                    }
                    if let Some(v) = entry.args {
                        a.args = v;
                    }
                    if let Some(v) = entry.protocol {
                        a.protocol = v;
                    }
                    a.env.extend(entry.env);
                }
                None => {
                    let Some(command) = entry.command.filter(|c| !c.is_empty()) else {
                        warnings.push(format!("{id}: a custom agent needs a \"command\""));
                        continue;
                    };
                    self.agents.push(AgentSpec {
                        name: entry.name.unwrap_or_else(|| id.clone()),
                        id,
                        command,
                        args: entry.args.unwrap_or_default(),
                        env: entry.env,
                        protocol: entry.protocol.unwrap_or(Protocol::Acp),
                        builtin: false,
                    });
                }
            }
        }
    }

    pub fn get(&self, id: &str) -> Option<&AgentSpec> {
        self.agents.iter().find(|a| a.id == id)
    }

    /// Find every agent's binary and its version (`--version`, in parallel, each within
    /// `timeout`). Blocks: call it off the UI thread.
    pub fn detect(&self, search: &SearchPath, timeout: Duration) -> Vec<Detected> {
        let path_var = search.to_var();
        self.detect_with(search, move |binary| {
            probe_version(binary, &path_var, timeout)
        })
    }

    /// [`Registry::detect`] with the version probe in the caller's hands: `probe` is called
    /// (in parallel) with each binary found, and only with those. Tests give one that never
    /// starts an installed CLI.
    pub fn detect_with(
        &self,
        search: &SearchPath,
        probe: impl Fn(&Path) -> Option<String> + Send + Sync + 'static,
    ) -> Vec<Detected> {
        let probe = std::sync::Arc::new(probe);
        let handles: Vec<_> = self
            .agents
            .iter()
            .cloned()
            .map(|spec| {
                // The fuse refuses a binary outside the temp dirs: it is not found, so a test's result
                // does not depend on the agents installed on the machine.
                let binary = search
                    .resolve(&spec.command)
                    .filter(|b| !nv_shell_env::agent_fuse::refuses_real_agent(b));
                let probe = probe.clone();
                thread::spawn(move || {
                    let version = binary.as_deref().and_then(|b| probe(b));
                    Detected {
                        spec,
                        binary,
                        version,
                    }
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    }
}
