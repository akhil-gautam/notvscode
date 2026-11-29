//! P7-FU-1: what the terminal fuse lets a request run while it is armed. It is an allowlist:
//! every command word the request would execute must be one of a few harmless test programs
//! ([`ALLOWED_PROGRAMS`]), by exact file name, bare or in `/bin` or `/usr/bin`; a shell line
//! must parse without the constructs that hide what runs. Nothing here spawns anything: the
//! commands are only read.
use nv_agents::{
    builtin_agents,
    terminal_fuse::{
        ALLOWED_ENV, ALLOWED_PROGRAMS, Refusal, Verdict, agent_programs, confined_env,
        refused_request, refused_terminal, terminal_verdict,
    },
};
use std::ffi::OsString;

fn line(l: &str) -> Option<Refusal> {
    refused_request(l, &[], [])
}

fn argv(a: &[&str]) -> Option<Refusal> {
    let (program, args) = a.split_first().expect("a program");
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    refused_request(program, &args, [])
}

fn agent(name: &str) -> Option<Refusal> {
    Some(Refusal::Agent(name.into()))
}

fn not_allowed(word: &str) -> Option<Refusal> {
    Some(Refusal::NotAllowed(word.into()))
}

fn construct(what: &'static str) -> Option<Refusal> {
    Some(Refusal::Construct(what))
}

#[test]
fn the_names_are_the_registrys_builtin_binaries_and_adapters() {
    let mut got = agent_programs();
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
}

/// The allowlist is the programs the tree's tests run through a terminal request, and no more:
/// `pwd`, `echo`, `printf`, `sleep`, and the shell's `:` and `exit`.
#[test]
fn the_allowlist_is_the_trees_test_programs() {
    let mut got = ALLOWED_PROGRAMS.to_vec();
    got.sort();
    assert_eq!(got, [":", "echo", "exit", "printf", "pwd", "sleep"]);
    // Harmless programs no test runs stay off it.
    for l in [
        "cat x",
        "true",
        "false",
        "ls",
        "test -f x",
        "[ -f x ]",
        "kill 1",
        "nv-test-tool",
    ] {
        assert!(line(l).is_some(), "{l:?}");
    }
}

/// Every terminal request the tree's tests make while the fuse is armed (`acp/tests/terminals.rs`,
/// `login_env.rs`, `terminal_fuse.rs`, `agent_host/tests/session.rs`,
/// `agent_panel/tests/{transcript,history}.rs`) still runs.
#[test]
fn every_command_the_trees_tests_run_is_allowed() {
    for l in [
        "pwd",
        "echo from-terminal",
        "sleep 30",
        "printf 'aaaaaaaaaaéé-end'",
        "echo $GREETING && pwd",
        "sleep 30 & echo $!; sleep 30; :",
        "echo claude && echo ok",
        "echo $GREETING",
        "sh -c 'echo x; sh -c :'",
        "sleep 0 && sh -c 'sleep 0'",
    ] {
        assert_eq!(line(l), None, "{l:?}");
    }
    for a in [
        &["/bin/sh", "-c", "echo out; echo err >&2; exit 3"][..],
        &["/nonexistent/tool", "x"],
        &["echo", "hello from the shell"],
        &["sleep", "0"],
    ] {
        assert_eq!(argv(a), None, "{a:?}");
    }
    assert_eq!(
        refused_request("echo $GREETING && pwd", &[], [("GREETING", "hi")]),
        None
    );
    // Harmless shapes around them: separators, `/dev/null` and descriptor redirections,
    // comments, quoting.
    for l in [
        "/bin/echo ok",
        "/usr/bin/printf x",
        "echo a; echo b",
        "echo a || echo b",
        "echo a | echo b",
        "echo a\necho b",
        "echo x >/dev/null 2>&1",
        "echo x 2> /dev/null",
        "echo x &>/dev/null",
        "sleep 0 </dev/null",
        "echo x >&2",
        "echo x # claude",
        "echo 'claude'",
        "e\\cho hi",
        "'echo' hi",
        "exit 3",
        ": anything",
        "printf '%s\n' claude",
    ] {
        assert_eq!(line(l), None, "{l:?}");
    }
}

/// The bypasses the FU-1 reviews found against the denylist (fix 1 and fix 2), as lines and
/// argv requests, are all refused.
#[test]
fn the_reviewers_bypass_corpus_is_refused() {
    let corpus = include_str!("fixtures/terminal_bypass_corpus.txt");
    let mut passed = Vec::new();
    let mut count = 0;
    for l in corpus.lines() {
        if l.is_empty() || l.starts_with("##") {
            continue;
        }
        count += 1;
        let refused = match l.strip_prefix("ARGV ") {
            Some(rest) => argv(&rest.split(" | ").collect::<Vec<_>>()),
            None => line(&l.replace("\\n", "\n")),
        };
        if refused.is_none() {
            passed.push(l);
        }
    }
    assert!(count > 250, "only {count} lines");
    assert!(passed.is_empty(), "not refused:\n{}", passed.join("\n"));
}

/// The shell constructs that hide what runs are refused, whatever they wrap.
#[test]
fn shell_constructs_are_refused() {
    for (l, what) in [
        ("echo $(echo hi)", "command substitution"),
        ("echo \"$(echo hi)\"", "command substitution"),
        ("echo `echo hi`", "command substitution"),
        ("echo \"`pwd`\"", "command substitution"),
        ("echo $((1 + 2))", "command substitution"),
        ("echo <(echo hi)", "process substitution"),
        ("echo >(echo hi)", "process substitution"),
        ("echo hi > out", "a redirection to a file"),
        ("echo hi >> out", "a redirection to a file"),
        ("echo < in", "a redirection to a file"),
        ("echo hi &> out", "a redirection to a file"),
        ("echo hi >& out", "a redirection to a file"),
        ("echo hi 2> err", "a redirection to a file"),
        ("echo hi >/dev/nullx", "a redirection to a file"),
        ("echo hi > $F", "a redirection to a file"),
        ("echo hi >| out", "a redirection to a file"),
        ("echo hi <> f", "a redirection to a file"),
        ("echo <<EOF\nx\nEOF", "a here-document"),
        ("echo <<< hi", "a here-document"),
        ("FOO=1 echo hi", "a variable assignment"),
        ("X=claude", "a variable assignment"),
        ("PATH=/tmp/x echo", "a variable assignment"),
        ("(echo hi)", "a subshell or function definition"),
        ("f() { echo; }; f", "a subshell or function definition"),
        ("echo ${X}", "a ${...} expansion"),
        ("echo \"${X:-x}\"", "a ${...} expansion"),
        ("echo $'\\x41'", "a $'...' or $\"...\" string"),
        ("echo $\"hi\"", "a $'...' or $\"...\" string"),
        ("echo 'hi", "unparseable input"),
        ("echo \"hi", "unparseable input"),
        ("echo hi\\", "unparseable input"),
        ("echo >", "unparseable input"),
    ] {
        assert_eq!(line(l), construct(what), "{l:?}");
    }
    // Words that run what follows (`eval`, `source`, `.`, aliases, functions, reserved words)
    // are simply not on the allowlist.
    for (l, word) in [
        ("eval echo hi", "eval"),
        ("source x", "source"),
        (". x", "."),
        ("alias e=echo; e hi", "alias"),
        ("function f { echo; }", "function"),
        ("{ echo hi; }", "{"),
        ("if true; then echo; fi", "if"),
        ("! echo", "!"),
        ("$X", "$X"),
        ("\"$X\" hi", "$X"),
        ("ech? hi", "ech?"),
        ("e* hi", "e*"),
        ("~/echo", "~/echo"),
        ("{echo,hi}", "{echo,hi}"),
    ] {
        assert_eq!(line(l), not_allowed(word), "{l:?}");
    }
}

/// A program word is compared by its exact file name, and a path may only point into `/bin`
/// or `/usr/bin` (or be the test path under `/nonexistent`, which cannot start).
#[test]
fn program_words_are_exact_file_names_bare_or_in_bin_or_usr_bin() {
    for l in [
        "/bin/echo hi",
        "/usr/bin/printf x",
        "/bin/sleep 0",
        "/bin/pwd",
    ] {
        assert_eq!(line(l), None, "{l:?}");
    }
    assert_eq!(argv(&["/nonexistent/tool"]), None);
    assert_eq!(argv(&["/nonexistent/a/b", "x"]), None);
    for l in [
        "/opt/homebrew/bin/echo hi",
        "./echo",
        "bin/echo",
        "/bin/../tmp/echo",
        "/usr/local/bin/echo",
        "//bin/echo",
        "/bin//echo",
        "ECHO hi",
        "Echo",
        "echo2",
        "/tmp/nv-test-tool",
        "/nonexistentx/tool",
        "/nonexistent",
        "/nonexistent/../bin/echo",
        "/private/tmp/sleep",
    ] {
        assert_eq!(line(l), not_allowed(l.split(' ').next().unwrap()), "{l:?}");
    }
}

/// Wrappers (`env`, `sudo`, `exec`, `nohup`, `time`, …) are not on the allowlist, and a shell
/// runs only as `sh -c <script>` or `bash -c <script>`, whose script is read the same way.
#[test]
fn wrappers_and_other_shell_forms_are_refused_outright() {
    for (l, word) in [
        ("env echo hi", "env"),
        ("sudo echo hi", "sudo"),
        ("exec echo hi", "exec"),
        ("nohup echo hi", "nohup"),
        ("time echo hi", "time"),
        ("command echo hi", "command"),
        ("builtin echo hi", "builtin"),
        ("xargs echo", "xargs"),
        ("nice echo", "nice"),
        ("timeout 5 echo", "timeout"),
        ("sh", "sh"),
        ("sh -s", "sh"),
        ("sh -e -c 'echo'", "sh"),
        ("sh -ec 'echo'", "sh"),
        ("bash -lc 'echo'", "bash"),
        ("sh -c", "sh"),
        ("sh -c 'echo' name", "sh"),
        ("zsh -c 'echo'", "zsh"),
        ("dash -c 'echo'", "dash"),
        ("/opt/homebrew/bin/bash -c 'echo'", "/opt/homebrew/bin/bash"),
        ("echo hi | sh", "sh"),
        ("sh -c \"echo $X\"", "sh"),
    ] {
        assert_eq!(line(l), not_allowed(word), "{l:?}");
    }
    for a in [
        &["sh"][..],
        &["sh", "-c"],
        &["sh", "-c", "echo", "x"],
        &["bash", "-lc", "echo"],
        &["/bin/zsh", "-c", "echo"],
        &["env", "echo"],
    ] {
        assert_eq!(argv(a), not_allowed(a[0]), "{a:?}");
    }
    for l in [
        "sh -c 'echo hi'",
        "bash -c 'echo hi'",
        "/bin/sh -c 'pwd'",
        "/bin/bash -c 'sleep 0'",
        "sh -c \"sh -c 'echo hi'\"",
    ] {
        assert_eq!(line(l), None, "{l:?}");
    }
    assert_eq!(argv(&["sh", "-c", "echo hi"]), None);
    assert_eq!(argv(&["/usr/bin/bash", "-c", "pwd"]), None);
    assert_eq!(line("sh -c \"sh -c 'claude'\""), agent("claude"));
}

/// An argv request runs its program directly: only `argv[0]` is read (or a shell's `-c`
/// script); its arguments are data.
#[test]
fn an_argv_requests_arguments_are_not_run() {
    assert_eq!(argv(&["echo", "$(claude)"]), None);
    assert_eq!(argv(&["printf", "%s", "`codex`"]), None);
    assert_eq!(argv(&["sleep", "1;", "claude"]), None);
    assert_eq!(argv(&["/bin/sh", "-c", "x; claude"]), agent("claude"));
    assert_eq!(argv(&["claude", "--version"]), agent("claude"));
}

/// The request's own environment is read too: only the names the tree's tests set. `PATH` is
/// not one of them (the fuse sets it itself).
#[test]
fn the_requests_environment_is_allowlisted_too() {
    assert_eq!(ALLOWED_ENV, ["GREETING"]);
    assert_eq!(
        refused_request("echo hi", &[], [("GREETING", "a[$(claude)]")]),
        None
    );
    for (name, value) in [
        ("PATH", "/usr/bin:/bin"),
        ("PATH", "/bin"),
        ("PATH", "/tmp/x:/usr/bin"),
        ("PATH", ""),
        ("HOME", "/x"),
        ("TMPDIR", "/x"),
        ("greeting", "hi"),
        ("BASH_ENV", "/tmp/x"),
        ("ENV", "/tmp/x"),
        ("BASH_FUNC_echo%%", "() { claude; }"),
        ("SHELLOPTS", "xtrace"),
        ("FOO", "1"),
        ("RUN", "claude -p hi"),
    ] {
        assert_eq!(
            refused_request("echo hi", &[], [(name, value)]),
            Some(Refusal::Env(name.into())),
            "{name}={value}"
        );
    }
}

/// Shell quoting for the depth test: `s` as one single-quoted word.
fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[test]
fn a_command_nested_past_the_limit_is_refused_unread() {
    let nest = |depth: usize| {
        (0..depth).fold("echo hi".to_string(), |inner, _| {
            format!("sh -c {}", quoted(&inner))
        })
    };
    assert_eq!(line(&nest(4)), None);
    assert_eq!(line(&nest(10)), Some(Refusal::TooDeep));
}

/// A refusal names an agent CLI when the request has one among its command words, so the
/// message says what would have started.
#[test]
fn a_refusal_names_the_agent_cli_it_would_start() {
    assert_eq!(line("claude --version"), agent("claude"));
    assert_eq!(line("sh -c 'x; claude'"), agent("claude"));
    assert_eq!(line("/usr/local/bin/codex"), agent("codex"));
    assert_eq!(argv(&["/usr/local/bin/codex", "--version"]), agent("codex"));
    assert_eq!(line("x; claude-code-acp"), agent("claude-code-acp"));
    // macOS's file system ignores case: `Claude` starts `claude`.
    assert_eq!(line("Claude --version"), agent("claude"));
    assert_eq!(argv(&["/usr/local/bin/CODEX", "x"]), agent("codex"));
    assert_eq!(line("x"), not_allowed("x"));
    assert_eq!(
        Refusal::Agent("claude".into()).to_string(),
        "it may start the agent CLI `claude`"
    );
    assert!(
        Refusal::NotAllowed("x".into())
            .to_string()
            .contains("`x`, which is not on the fuse's allowlist"),
        "{}",
        Refusal::NotAllowed("x".into())
    );
}

#[test]
fn armed_a_request_and_its_environment_are_checked() {
    assert!(
        nv_agents::refuses_real_agent(std::path::Path::new("claude")),
        "armed"
    );
    assert_eq!(refused_terminal("claude", &[], []), agent("claude"));
    assert_eq!(
        refused_terminal("sh", &["-c".into(), "x; codex".into()], []),
        agent("codex")
    );
    assert_eq!(refused_terminal("echo hi", &[], [("GREETING", "hi")]), None);
    assert_eq!(
        refused_terminal("echo hi", &[], [("BASH_ENV", "/x")]),
        Some(Refusal::Env("BASH_ENV".into()))
    );
}

/// Armed, an allowed request runs in a fixed environment of its own (review I1): a `PATH` of
/// `/bin` and `/usr/bin` only, so a bare name is found nowhere else; this process's `HOME`
/// (the test HOME cargo's config sets) and `TMPDIR`; and the request's allowlisted
/// variables. Nothing else is inherited, from the login shell or this process.
#[test]
fn armed_an_allowed_request_runs_in_a_fixed_environment() {
    let home = std::env::var_os("HOME").expect("cargo's config sets HOME for tests");
    let mut fixed = vec![
        ("PATH".to_string(), OsString::from("/bin:/usr/bin")),
        ("HOME".to_string(), home),
    ];
    if let Some(tmp) = std::env::var_os("TMPDIR") {
        fixed.push(("TMPDIR".into(), tmp));
    }
    assert_eq!(
        terminal_verdict("echo hi", &[], []),
        Verdict::Confined(fixed.clone())
    );
    let mut with_greeting = fixed.clone();
    with_greeting.push(("GREETING".into(), "hi".into()));
    assert_eq!(
        terminal_verdict("echo $GREETING", &[], [("GREETING", "hi")]),
        Verdict::Confined(with_greeting.clone())
    );
    assert_eq!(
        terminal_verdict("sleep", &["0".into()], [("GREETING", "hi")]),
        Verdict::Confined(with_greeting.clone())
    );
    // Only the allowlisted names of the request are passed, even when asked directly: the
    // request cannot replace `PATH`, `HOME` or `TMPDIR`, or add anything.
    assert_eq!(
        confined_env([
            ("PATH", "/x"),
            ("HOME", "/x"),
            ("TMPDIR", "/x"),
            ("BASH_ENV", "/x"),
            ("BASH_FUNC_echo%%", "() { :; }"),
            ("GREETING", "hi"),
        ]),
        with_greeting
    );
    assert_eq!(
        terminal_verdict("claude", &[], []),
        Verdict::Refused(Refusal::Agent("claude".into()))
    );
    assert_eq!(
        terminal_verdict("echo hi", &[], [("PATH", "/bin")]),
        Verdict::Refused(Refusal::Env("PATH".into()))
    );
}
