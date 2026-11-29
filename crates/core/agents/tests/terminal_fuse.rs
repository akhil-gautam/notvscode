//! P7-FU-1: what the terminal fuse lets a request run while it is armed. It is an allowlist:
//! every command word the request would execute must be one of a few harmless test programs
//! ([`ALLOWED_PROGRAMS`]), by exact file name, bare or in `/bin` or `/usr/bin`; a shell line
//! must parse without the constructs that hide what runs. Nothing here spawns anything: the
//! commands are only read.
use nv_agents::{
    builtin_agents,
    terminal_fuse::{
        ALLOWED_ENV, ALLOWED_PROGRAMS, ALLOWED_REFERENCES, Refusal, Verdict, agent_programs,
        confined_env, refused_request, refused_terminal, terminal_verdict,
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
/// `pwd`, `echo`, `sleep`, and the shell's `:` and `exit`. A line may expand only
/// `$GREETING`.
#[test]
fn the_allowlist_is_the_trees_test_programs() {
    let mut got = ALLOWED_PROGRAMS.to_vec();
    got.sort();
    assert_eq!(got, [":", "echo", "exit", "pwd", "sleep"]);
    assert_eq!(ALLOWED_REFERENCES, ["GREETING"]);
    // Harmless programs no test runs stay off it: `printf` (whose builtin `-v` assigns any
    // variable) and `bash` among them.
    for (l, word) in [
        ("cat x", "cat"),
        ("true", "true"),
        ("false", "false"),
        ("ls", "ls"),
        ("test -f x", "test"),
        ("kill 1", "kill"),
        ("nv-test-tool", "nv-test-tool"),
        ("printf x", "printf"),
        ("/usr/bin/printf x", "/usr/bin/printf"),
        ("printf -v x y", "printf"),
        ("bash -c 'echo hi'", "bash"),
        ("/bin/bash -c 'echo hi'", "/bin/bash"),
    ] {
        assert_eq!(line(l), not_allowed(word), "{l:?}");
    }
    assert_eq!(argv(&["printf", "x"]), not_allowed("printf"));
    assert_eq!(argv(&["bash", "-c", "echo hi"]), not_allowed("bash"));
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
        "echo 'aaaaaaaaaaéé-end'",
        "echo $GREETING && pwd",
        "sh -c 'echo started; sleep 30'; :",
        "echo claude && echo ok",
        "echo $GREETING",
        "sh -c 'echo x; sh -c :'",
        "sleep 0 && sh -c 'sleep 0'",
    ] {
        assert_eq!(line(l), None, "{l:?}");
    }
    for a in [
        &["/bin/sh", "-c", "echo out; sleep x; exit 3"][..],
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
    // The whole grammar: words of `[A-Za-z0-9_./:,=+-]`, plain single quotes, double quotes
    // with no `$`, backslash or backtick, `;`, `&&`, `||`, blanks, and `$GREETING` or
    // `${GREETING}`.
    for l in [
        "/bin/echo ok",
        "/usr/bin/sleep 0",
        "echo a; echo b",
        "echo a || echo b",
        "echo a&&echo b",
        "echo a;echo b",
        "  echo\thi  ",
        "echo 'claude'",
        "'echo' hi",
        "\"echo\" hi",
        "e'ch'o hi",
        "exit 3",
        ": anything",
        "echo a=b c,d e:f g+h -i ./j_k",
        "echo 'a $(b) `c` \"d\" * ? [e] {f} ~ ! # < > | & ; é'",
        "echo \"a ' * ? [e] {f} ~ ! # < > | & ; é\"",
        "echo ''\"\"",
        "echo ${GREETING}",
        "echo x$GREETING,y${GREETING}z",
        "echo FOO=bar",
    ] {
        assert_eq!(line(l), None, "{l:?}");
    }
}

/// A corpus line: `OK ` (it must be allowed) and the request it stands for, as `(command, args,
/// env)`. `ENV K=V ;; ` sets K; `ARGV a | b` is an argv request; `\n`, `\r` and `\t` are
/// a newline, a carriage return and a tab; `EMPTY` is the empty line.
fn corpus_request(l: &str) -> (bool, String, Vec<String>, Vec<(String, String)>) {
    let (ok, mut l) = match l.strip_prefix("OK ") {
        Some(rest) => (true, rest),
        None => (false, l),
    };
    let mut env = Vec::new();
    while let Some((set, rest)) = l.strip_prefix("ENV ").and_then(|r| r.split_once(" ;; ")) {
        let (k, v) = set.split_once('=').expect("ENV K=V");
        env.push((k.to_string(), v.to_string()));
        l = rest;
    }
    let text = l
        .replace("\\n", "\n")
        .replace("\\r", "\r")
        .replace("\\t", "\t");
    let (command, args) = match text.strip_prefix("ARGV ") {
        Some(rest) => {
            let mut a = rest.split(" | ").map(String::from);
            (a.next().expect("a program"), a.collect())
        }
        None if text == "EMPTY" => (String::new(), Vec::new()),
        None => (text, Vec::new()),
    };
    (ok, command, args, env)
}

/// The bypasses the FU-1 reviews found (fix 1, 2 and 3, including the fix 3 review's C1 `$[…]`
/// and C2 backslash-newline forms), as lines, argv requests and requests with an
/// environment, are all refused; only the few harmless lines marked `OK` run. Nothing is run
/// here: the lines are only read.
#[test]
fn the_reviewers_bypass_corpus_is_refused() {
    let corpus = include_str!("fixtures/terminal_bypass_corpus.txt");
    let mut wrong = Vec::new();
    let (mut count, mut allowed) = (0, 0);
    for l in corpus.lines() {
        if l.is_empty() || l.starts_with("##") {
            continue;
        }
        count += 1;
        let (ok, command, args, env) = corpus_request(l);
        allowed += usize::from(ok);
        let refused = refused_request(
            &command,
            &args,
            env.iter().map(|(k, v)| (k.as_str(), v.as_str())),
        );
        if refused.is_none() != ok {
            wrong.push(format!("{l}  ->  {refused:?}"));
        }
    }
    assert!(count > 450, "only {count} lines");
    assert!(allowed < 20, "{allowed} allowed");
    assert!(wrong.is_empty(), "misread:\n{}", wrong.join("\n"));
}

/// The fix 3 review's C1 and C2 lines, each refused for what it is.
#[test]
fn the_fix_3_reviews_c1_and_c2_lines_are_refused() {
    let dollar = construct("a `$` form other than `$NAME` or `${NAME}`");
    let backslash = construct("a backslash");
    for (l, want) in [
        // C1: `printf -v` and `$[…]` arithmetic.
        (
            "printf -v x '%s' 'a[$(claude --version)]'; echo $[x]",
            dollar.clone(),
        ),
        ("echo $[x]", dollar.clone()),
        ("exit $[x]", dollar.clone()),
        (": $[GREETING]", dollar.clone()),
        (
            "echo \"$[x]\"",
            construct("an expansion inside double quotes"),
        ),
        ("printf -v x y", not_allowed("printf")),
        ("printf -v PATH /x; sleep 1", not_allowed("printf")),
        (
            "printf -v x %s y",
            construct("a character outside the fuse's grammar"),
        ),
        (
            "sh -c \"printf -v x %s 'a[\\$(claude)]'; echo \\$[x]\"",
            backslash.clone(),
        ),
        // C2: a backslash-newline after `$`.
        ("echo $\\\n{x}", dollar.clone()),
        ("echo $\\\n[GREETING]", dollar.clone()),
        ("echo x\\\n", backslash.clone()),
        (
            "echo \"$\\\n{x}\"",
            construct("an expansion inside double quotes"),
        ),
        ("echo \\'; claude; echo \\'", backslash.clone()),
        ("e\\cho hi", backslash.clone()),
        ("echo 'a\\b'", backslash.clone()),
        ("echo \"a\\b\"", backslash.clone()),
    ] {
        assert_eq!(line(l), want, "{l:?}");
    }
    let env = [("GREETING", "a[$(claude)]")];
    assert_eq!(
        refused_request("echo $[GREETING]", &[], env),
        dollar.clone()
    );
    assert_eq!(
        refused_request("echo ${GREETING:GREETING}", &[], env),
        construct("a ${...} expansion")
    );
    // The value is data: `echo $GREETING` prints it.
    assert_eq!(refused_request("echo $GREETING", &[], env), None);
    assert_eq!(
        argv(&["sh", "-c", "printf -v x y; echo $[x]"]),
        dollar.clone()
    );
    assert_eq!(
        argv(&["/bin/bash", "-c", "echo $[x]"]),
        not_allowed("/bin/bash")
    );
}

/// The shell constructs that hide what runs, and every character outside the grammar, are
/// refused, whatever they wrap.
#[test]
fn shell_constructs_are_refused() {
    let dollar = "a `$` form other than `$NAME` or `${NAME}`";
    for (l, what) in [
        ("echo $(echo hi)", "command substitution"),
        ("echo $((1 + 2))", "command substitution"),
        ("echo `echo hi`", "command substitution"),
        ("echo a`", "command substitution"),
        ("echo \"`pwd`\"", "command substitution"),
        ("echo \"$(echo hi)\"", "an expansion inside double quotes"),
        ("echo \"$GREETING\"", "an expansion inside double quotes"),
        ("echo ${X:-x}", "a ${...} expansion"),
        ("echo ${GREETING:-x}", "a ${...} expansion"),
        ("echo ${GREETING:0:1}", "a ${...} expansion"),
        ("echo ${#GREETING}", "a ${...} expansion"),
        ("echo ${!GREETING}", "a ${...} expansion"),
        ("echo ${GREETING", "a ${...} expansion"),
        ("echo ${}", "a ${...} expansion"),
        ("echo $[1]", dollar),
        ("echo $'\\x41'", dollar),
        ("echo $\"hi\"", dollar),
        ("echo $", dollar),
        ("echo $ x", dollar),
        ("echo $$", dollar),
        ("echo $!", dollar),
        ("echo $?", dollar),
        ("echo $#", dollar),
        ("echo $@", dollar),
        ("echo $*", dollar),
        ("echo $-", dollar),
        ("echo $0", dollar),
        ("echo $1", dollar),
        ("echo a\\b", "a backslash"),
        ("echo hi\\", "a backslash"),
        ("echo a\necho b", "a newline"),
        ("echo 'a\nb'", "a newline"),
        ("echo \"a\nb\"", "a newline"),
        ("echo a\rb", "a newline"),
        // A newline where a word would start, not inside one.
        ("echo hi \nclaude", "a newline"),
        ("echo hi;\nclaude", "a newline"),
        ("echo hi &&\nclaude", "a newline"),
        ("\necho hi", "a newline"),
        ("echo hi > out", "a redirection"),
        ("echo hi >/dev/null", "a redirection"),
        ("echo hi 2>&1", "a redirection"),
        ("echo hi >&2", "a redirection"),
        ("echo < in", "a redirection"),
        ("echo <<EOF", "a redirection"),
        ("echo <(echo hi)", "a redirection"),
        ("echo a | echo b", "a pipe"),
        ("echo hi |", "a pipe"),
        ("sleep 30 & echo hi", "a background job"),
        ("echo hi &", "a background job"),
        ("echo hi &>/dev/null", "a background job"),
        ("(echo hi)", "a subshell or function definition"),
        ("f() { echo; }; f", "a subshell or function definition"),
        ("echo cl*", "a glob"),
        ("echo ech?", "a glob"),
        ("echo [ab]", "a glob"),
        ("echo a]", "a glob"),
        ("{ echo hi; }", "braces"),
        ("echo {a,b}", "braces"),
        ("echo a}", "braces"),
        // Each of a pair alone, so neither is read as a word character.
        ("echo [", "a glob"),
        ("echo a[b", "a glob"),
        ("echo {", "braces"),
        ("echo a{b", "braces"),
        ("echo a(b", "a subshell or function definition"),
        ("echo a)b", "a subshell or function definition"),
        ("~/echo", "a tilde"),
        ("echo ~", "a tilde"),
        ("! echo", "`!`"),
        ("echo !x", "`!`"),
        ("echo x # claude", "a comment"),
        ("echo x#y", "a comment"),
        ("echo %", "a character outside the fuse's grammar"),
        ("echo @", "a character outside the fuse's grammar"),
        ("echo ^", "a character outside the fuse's grammar"),
        ("echo é", "a character outside the fuse's grammar"),
        ("ｅｃｈｏ hi", "a character outside the fuse's grammar"),
        ("echo \u{0}", "a character outside the fuse's grammar"),
        ("echo 'hi", "unparseable input"),
        ("echo \"hi", "unparseable input"),
        ("", "an empty command"),
        ("  ", "an empty command"),
        ("echo hi;", "an empty command"),
        ("; echo hi", "an empty command"),
        ("echo hi;; echo", "an empty command"),
        ("echo hi && && echo", "an empty command"),
        ("echo hi ||", "an empty command"),
        ("FOO=1 echo hi", "a variable assignment"),
        ("X=claude", "a variable assignment"),
        ("PATH=/x sleep 1", "a variable assignment"),
        ("echo; PATH=/x; sleep 1", "a variable assignment"),
    ] {
        assert_eq!(line(l), construct(what), "{l:?}");
    }
    // A variable off the list, bare or braced, and wherever it sits in a word.
    for (l, name) in [
        ("echo $PATH", "PATH"),
        ("echo $HOME", "HOME"),
        ("echo $IFS", "IFS"),
        ("echo ${PATH}", "PATH"),
        ("echo $GREETINGX", "GREETINGX"),
        ("echo x$X", "X"),
        ("echo $_", "_"),
        ("e${IFS}cho", "IFS"),
    ] {
        assert_eq!(line(l), Some(Refusal::Variable(name.into())), "{l:?}");
    }
    assert_eq!(
        Refusal::Variable("PATH".into()).to_string(),
        "it expands `$PATH`, which the fuse does not allow"
    );
    // Words that run what follows (`eval`, `source`, `.`, aliases, functions, reserved words)
    // are simply not on the allowlist, and an expansion is never a command word.
    for (l, word) in [
        ("eval echo hi", "eval"),
        ("source x", "source"),
        (". x", "."),
        ("alias e=echo", "alias"),
        ("function f", "function"),
        ("if true; then echo; fi", "if"),
        ("$GREETING", "$GREETING"),
        ("${GREETING} hi", "${GREETING}"),
        ("ech$GREETING", "ech$GREETING"),
        ("\"X\"=1 echo", "X=1"),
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
        "/usr/bin/sleep 0",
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
/// runs only as `sh -c <script>`, whose script is read the same way.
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
        ("bash -c 'echo hi'", "bash"),
        ("/bin/bash -c 'sleep 0'", "/bin/bash"),
        ("sh -c", "sh"),
        ("sh -c 'echo' name", "sh"),
        ("zsh -c 'echo'", "zsh"),
        ("dash -c 'echo'", "dash"),
        ("/opt/homebrew/bin/bash -c 'echo'", "/opt/homebrew/bin/bash"),
    ] {
        assert_eq!(line(l), not_allowed(word), "{l:?}");
    }
    for a in [
        &["sh"][..],
        &["sh", "-c"],
        &["sh", "-c", "echo", "x"],
        &["bash", "-lc", "echo"],
        &["bash", "-c", "echo hi"],
        &["/usr/bin/bash", "-c", "pwd"],
        &["/bin/zsh", "-c", "echo"],
        &["env", "echo"],
    ] {
        assert_eq!(argv(a), not_allowed(a[0]), "{a:?}");
    }
    for l in [
        "sh -c 'echo hi'",
        "/bin/sh -c 'pwd'",
        "sh -c \"sh -c 'echo hi'\"",
    ] {
        assert_eq!(line(l), None, "{l:?}");
    }
    assert_eq!(argv(&["sh", "-c", "echo hi"]), None);
    assert_eq!(line("sh -c \"sh -c 'claude'\""), agent("claude"));
    assert_eq!(
        line("echo hi | sh"),
        construct("a pipe"),
        "a pipe into a shell"
    );
    assert_eq!(
        line("sh -c \"echo $GREETING\""),
        construct("an expansion inside double quotes")
    );
    // A script that expands is not read, so the shell runs only as a program, which it is not.
    assert_eq!(line("sh -c $GREETING"), not_allowed("sh"));
}

/// An argv request runs its program directly: only `argv[0]` is read (or a shell's `-c`
/// script); its arguments are data.
#[test]
fn an_argv_requests_arguments_are_not_run() {
    assert_eq!(argv(&["echo", "$(claude)"]), None);
    assert_eq!(argv(&["echo", "%s", "`codex`"]), None);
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

/// Shell quoting for the depth test: `s` as one word, single quotes written as `"'"` between
/// single-quoted runs (the grammar has no backslash).
fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\"'\"'"))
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
