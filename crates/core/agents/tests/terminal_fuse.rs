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
fn the_names_are_the_registrys_builtin_binaries() {
    let mut got = names();
    got.sort();
    let mut want: Vec<String> = builtin_agents().into_iter().map(|a| a.command).collect();
    want.sort();
    assert_eq!(got, want);
    for n in ["claude", "codex", "gemini", "opencode"] {
        assert!(got.iter().any(|g| g == n), "{n} is a builtin agent");
    }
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
