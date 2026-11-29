//! P7-FU-1: which terminal commands may start an agent CLI. Nothing here spawns anything:
//! the commands are only read.
use nv_agents::{
    builtin_agents,
    terminal_fuse::{
        Refusal, agent_in_argv, agent_in_command_line, agent_programs, refused_terminal,
    },
};

fn names() -> Vec<String> {
    agent_programs()
}

fn line(l: &str) -> Option<Refusal> {
    agent_in_command_line(l, &names())
}

fn argv(a: &[&str]) -> Option<Refusal> {
    agent_in_argv(
        &a.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        &names(),
    )
}

fn agent(name: &str) -> Option<Refusal> {
    Some(Refusal::Agent(name.into()))
}

#[test]
fn the_names_are_the_registrys_builtin_binaries_and_adapters() {
    let mut got = names();
    got.sort();
    let mut want: Vec<String> = builtin_agents()
        .into_iter()
        .flat_map(|a| {
            let adapters: Vec<String> = a.adapters().iter().map(|s| s.to_string()).collect();
            std::iter::once(a.command).chain(adapters)
        })
        .collect();
    want.sort();
    assert_eq!(got, want);
    for n in [
        "claude",
        "codex",
        "gemini",
        "opencode",
        "claude-code-acp",
        "claude-agent-acp",
        "codex-acp",
    ] {
        assert!(
            got.iter().any(|g| g == n),
            "{n} is a builtin agent or adapter"
        );
    }
    // A custom agent (agents.json) is not a builtin: no adapters.
    let mut r = nv_agents::Registry::default();
    r.apply_config(r#"{"mine": {"command": "my-agent"}}"#, &mut Vec::new());
    assert!(r.get("mine").unwrap().adapters().is_empty());
}

#[test]
fn the_three_requests_of_the_brief_are_refused() {
    assert_eq!(line("claude --version"), agent("claude"));
    assert_eq!(line("sh -c 'x; claude'"), agent("claude"));
    assert_eq!(line("/usr/local/bin/codex"), agent("codex"));
    assert_eq!(argv(&["/usr/local/bin/codex", "--version"]), agent("codex"));
}

#[test]
fn every_command_position_is_read() {
    for (l, name) in [
        // Separators and grouping.
        ("x; claude", "claude"),
        ("x && claude", "claude"),
        ("x || claude", "claude"),
        ("x | claude", "claude"),
        ("x & claude", "claude"),
        ("x\nclaude", "claude"),
        ("(claude)", "claude"),
        ("{ claude; }", "claude"),
        ("if true; then claude; fi", "claude"),
        ("! claude", "claude"),
        // Substitutions, bare and quoted.
        ("echo $(claude)", "claude"),
        ("echo `claude`", "claude"),
        ("echo \"$(gemini -p hi)\"", "gemini"),
        ("echo \"`opencode`\"", "opencode"),
        ("echo $(echo $(codex))", "codex"),
        // Assignments and redirections before the command.
        ("FOO=1 claude", "claude"),
        ("2>/dev/null claude", "claude"),
        (">out claude", "claude"),
        // Wrappers.
        ("exec claude", "claude"),
        ("env FOO=1 claude", "claude"),
        ("env -i claude", "claude"),
        ("command claude", "claude"),
        ("nohup opencode &", "opencode"),
        ("time claude", "claude"),
        ("timeout 5 claude", "claude"),
        ("sudo -u x codex", "codex"),
        ("echo x | xargs claude", "claude"),
        ("find . -exec claude {} \\;", "claude"),
        ("env sh -c 'gemini --acp'", "gemini"),
        // Shells and eval.
        ("bash -lc 'codex exec'", "codex"),
        ("sh -c \"sh -c 'claude'\"", "claude"),
        ("eval 'claude -p x'", "claude"),
        ("echo claude | bash", "claude"),
        ("echo 'x; codex' | sh", "codex"),
        ("printf 'codex' | sh -s", "codex"),
        // Paths, quoting and case.
        ("./claude", "claude"),
        ("/opt/homebrew/bin/gemini --acp", "gemini"),
        ("'claude'", "claude"),
        ("\"cla\"ude", "claude"),
        ("c\\laude", "claude"),
        ("CLAUDE", "claude"),
        ("Codex app-server", "codex"),
    ] {
        assert_eq!(line(l), agent(name), "{l:?}");
    }
}

#[test]
fn a_direct_command_is_read_by_its_program_and_what_it_runs() {
    assert_eq!(argv(&["claude", "--version"]), agent("claude"));
    assert_eq!(argv(&["sh", "-c", "x; claude"]), agent("claude"));
    assert_eq!(
        argv(&["/bin/sh", "-c", "exec gemini --acp"]),
        agent("gemini")
    );
    assert_eq!(argv(&["env", "claude"]), agent("claude"));
    assert_eq!(
        argv(&["/usr/bin/env", "FOO=1", "opencode"]),
        agent("opencode")
    );
}

#[test]
fn a_harmless_command_or_one_that_only_mentions_an_agent_is_not_refused() {
    for l in [
        "echo hi",
        "pwd",
        "echo claude",
        "echo 'x; claude'",
        "grep -r codex .",
        "cat claude.md",
        "claude-tool --x",
        "ls /usr/local/bin/codex",
        "echo x > claude",
        "echo x # claude",
        "sleep 30 & echo $! > '/tmp/f'; sleep 30; :",
        "echo out; echo err >&2; exit 3",
        "printf 'aaaaaaaaaaéé-end'",
        "sh -c 'echo claude'",
        "bash script.sh",
    ] {
        assert_eq!(line(l), None, "{l:?}");
    }
    assert_eq!(argv(&["echo", "claude"]), None);
    assert_eq!(argv(&["/bin/sh", "-c", "echo claude"]), None);
    // A shell started directly reads a null stdin: there is nothing to run.
    assert_eq!(argv(&["sh"]), None);
}

#[test]
fn a_command_nested_past_the_limit_is_refused_unread() {
    let deep = format!("{}x{}", "$(".repeat(40), ")".repeat(40));
    assert_eq!(line(&deep), Some(Refusal::TooDeep));
    let shallow = format!("{}x{}", "$(".repeat(5), ")".repeat(5));
    assert_eq!(line(&shallow), None);
}

#[test]
fn armed_a_request_or_a_value_it_expands_is_refused() {
    assert!(
        nv_agents::refuses_real_agent(std::path::Path::new("claude")),
        "armed"
    );
    assert_eq!(refused_terminal("claude", &[], []), agent("claude"));
    assert_eq!(
        refused_terminal("sh", &["-c".into(), "x; codex".into()], []),
        agent("codex")
    );
    assert_eq!(
        refused_terminal("sh -c \"$RUN\"", &[], ["claude -p hi"]),
        agent("claude")
    );
    assert_eq!(refused_terminal("echo hi", &[], ["hi"]), None);
}

/// Fix 1 (review M1): more wrappers, `function`, package runners, inline interpreters and
/// the adapter CLIs.
#[test]
fn wrappers_runners_interpreters_and_adapters_are_read() {
    for (l, name) in [
        ("sandbox-exec -n no-network claude", "claude"),
        ("taskpolicy -b claude", "claude"),
        ("screen -dm claude", "claude"),
        ("tmux new -d 'claude --x'", "claude"),
        ("ssh localhost claude", "claude"),
        ("env -S 'claude --version'", "claude"),
        ("env --split-string='codex exec'", "codex"),
        ("fish --command=gemini", "gemini"),
        ("trap 'x; claude' EXIT", "claude"),
        ("function f { claude; }; f", "claude"),
        ("function f { x; opencode; }", "opencode"),
        // Package runners with an agent or adapter package.
        ("npx @anthropic-ai/claude-code", "claude"),
        ("npx -y @openai/codex", "codex"),
        ("bunx @google/gemini-cli", "gemini"),
        ("pnpm dlx opencode-ai", "opencode"),
        ("yarn dlx @zed-industries/codex-acp", "codex"),
        ("npm exec -- @zed-industries/claude-code-acp", "claude"),
        // Inline interpreters: an agent's name as a word of the code.
        ("python3 -c 'import os; os.system(\"claude\")'", "claude"),
        (
            "node -e \"require('child_process').execSync('codex')\"",
            "codex",
        ),
        ("perl -e 'exec \"claude\"'", "claude"),
        ("osascript -e 'do shell script \"gemini\"'", "gemini"),
        ("awk 'BEGIN{system(\"opencode\")}'", "opencode"),
        ("ruby -e 'system(%q(claude))'", "claude"),
        // The adapter CLIs themselves.
        ("claude-code-acp", "claude-code-acp"),
        ("/opt/x/codex-acp --stdio", "codex-acp"),
        ("x; claude-agent-acp", "claude-agent-acp"),
    ] {
        assert_eq!(line(l), agent(name), "{l:?}");
    }
    assert_eq!(
        argv(&["python3", "-c", "import os; os.system('claude')"]),
        agent("claude")
    );
    assert_eq!(argv(&["env", "-S", "claude --version"]), agent("claude"));
    assert_eq!(argv(&["npx", "-y", "@openai/codex"]), agent("codex"));
    for l in [
        "python3 -c 'print(1)'",
        "npx prettier --check .",
        "node script.js",
        "tmux ls",
        "awk '{print $1}' file",
        "npm test",
        "python3 -c 'print(\"claudette\")'",
    ] {
        assert_eq!(line(l), None, "{l:?}");
    }
}

/// Fix 2 (review I1): package runners (`npx`, `bunx`, `pnpm dlx`, `uvx`, …) and inline
/// interpreters (`python3 -c`, `node -e`, `osascript`, …) are also refused behind any
/// wrapper (`env`, `time`, `nohup`, `nice`, `timeout`, `command`, `exec`, `sudo`, …), as a
/// shell line and as an argv list.
#[test]
fn runners_and_interpreters_behind_wrappers_are_refused() {
    for (l, name) in [
        ("env npx @anthropic-ai/claude-code", "claude"),
        ("time bunx @google/gemini-cli", "gemini"),
        (
            "env python3 -c 'import subprocess as s; s.run([\"claude\"])'",
            "claude",
        ),
        (
            "nohup node -e \"require('child_process').spawnSync('codex',[])\"",
            "codex",
        ),
        ("env -i osascript -e 'do shell script \"gemini\"'", "gemini"),
        ("nice -n 10 pnpm dlx @openai/codex", "codex"),
        ("timeout 5 uvx claude-code", "claude"),
        ("command npx @anthropic-ai/claude-code", "claude"),
        ("exec uvx @google/gemini-cli", "gemini"),
        ("sudo -u x bunx @anthropic-ai/claude-code", "claude"),
        ("env trap 'claude' EXIT", "claude"),
        ("uvx @anthropic-ai/claude-code", "claude"),
    ] {
        assert_eq!(line(l), agent(name), "{l:?}");
    }
    assert_eq!(
        argv(&[
            "/usr/bin/nohup",
            "/opt/homebrew/bin/npx",
            "@anthropic-ai/claude-code"
        ]),
        agent("claude")
    );
    assert_eq!(
        argv(&[
            "env",
            "python3",
            "-c",
            "import subprocess as s; s.run([\"claude\"])"
        ]),
        agent("claude")
    );
    assert_eq!(
        argv(&["time", "bunx", "@google/gemini-cli"]),
        agent("gemini")
    );
    assert_eq!(
        argv(&["sudo", "-u", "x", "pnpm", "dlx", "@openai/codex"]),
        agent("codex")
    );
    for l in [
        "env npx prettier --check .",
        "nohup python3 -c 'print(1)'",
        "env FOO=bar/node printenv FOO",
    ] {
        assert_eq!(line(l), None, "{l:?}");
    }
}

/// Fix 2 (review m4): `open` (LaunchServices), `ssh` ProxyCommand/LocalCommand, `git -c`,
/// other launchers, manager options before the verb, and agent entry-point paths.
#[test]
fn open_and_launchers_from_review_are_refused() {
    for l in [
        "open /opt/homebrew/bin/claude",
        "open -a Terminal",
        "open .",
        "/usr/bin/open https://example.com",
        "env open /tmp/x",
        "sh -c 'open -a Calculator'",
    ] {
        assert_eq!(line(l), Some(Refusal::LaunchServices), "{l:?}");
    }
    assert_eq!(
        argv(&["/usr/bin/open", "-a", "Terminal"]),
        Some(Refusal::LaunchServices)
    );
    assert_eq!(argv(&["env", "open", "."]), Some(Refusal::LaunchServices));
    for (l, name) in [
        ("ssh -o ProxyCommand=claude x", "claude"),
        ("ssh -oProxyCommand=claude x", "claude"),
        ("ssh -o LocalCommand=codex x", "codex"),
        ("git -c alias.x='!claude' x", "claude"),
        ("git -c core.pager=claude diff", "claude"),
        ("git -c core.editor=codex commit", "codex"),
        ("env git -c alias.x='!gemini' x", "gemini"),
        ("expect -c 'spawn claude'", "claude"),
        ("launchctl submit -- claude", "claude"),
        ("at now <<< claude", "claude"),
        ("mise exec -- claude", "claude"),
        ("direnv exec . claude", "claude"),
        ("xcrun claude", "claude"),
        ("chroot / claude", "claude"),
        ("gdb -ex 'shell claude'", "claude"),
        ("lldb -o 'platform shell claude'", "claude"),
        ("busybox sh -c claude", "claude"),
        ("npm --prefix /x exec @openai/codex", "codex"),
        ("pnpm --dir /x dlx @anthropic-ai/claude-code", "claude"),
        ("yarn --cwd /x dlx @google/gemini-cli", "gemini"),
        ("corepack pnpm dlx @openai/codex", "codex"),
        (
            "/opt/node_modules/@anthropic-ai/claude-code/cli.js",
            "claude",
        ),
        ("~/.local/share/claude/versions/1.0.0", "claude"),
        ("/x/@google/gemini-cli/dist/index.js", "gemini"),
        ("/x/@openai/codex/bin/codex.js", "codex"),
    ] {
        assert_eq!(line(l), agent(name), "{l:?}");
    }
    assert_eq!(
        argv(&["ssh", "-o", "ProxyCommand=claude", "x"]),
        agent("claude")
    );
    assert_eq!(
        argv(&["git", "-c", "alias.x=!claude", "x"]),
        agent("claude")
    );
    for l in [
        "git status",
        "git commit -m claude",
        "git log -S codex",
        "ssh -o ProxyCommand='nc host 22' host",
    ] {
        assert_eq!(line(l), None, "{l:?}");
    }
}
