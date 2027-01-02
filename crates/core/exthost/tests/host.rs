//! The host's start, calls both ways and its end, against a small stand-in written in Perl
//! (which macOS and Linux both have), started the way the real one is.
use futures::executor::block_on;
use nv_exthost::{Arg, CallError, Event, Host, Launch, Reply, StartError};
use serde_json::json;
use std::{
    path::Path,
    time::{Duration, Instant},
};

/// The handshake, and helpers to read and write messages.
const SPEAKS: &str = r#"
use strict; use IO::Socket::UNIX; $| = 1;
my $s = IO::Socket::UNIX->new(Peer => $ENV{VSCODE_EXTHOST_IPC_HOOK}) or die "no socket";
my $id = 0;
sub put { my $d = shift; $s->print(pack('CNNN', 1, ++$id, 0, length $d) . $d); $s->flush; }
sub raw { my $n = shift; my $b = ''; while (length $b < $n) { my $r = sysread($s, $b, $n - length $b, length $b); exit 0 unless $r; } $b }
sub get { while (1) { my ($k, $i, $a, $n) = unpack('CNNN', raw(13)); my $d = $n ? raw($n) : ''; return $d if $k == 1; } }
put("\x02"); my $init = get(); put("\x01");
"#;

fn launch(dir: &Path, program: &str, script: &str) -> Launch {
    std::fs::create_dir_all(dir.join("out")).unwrap();
    std::fs::write(dir.join("out/bootstrap-fork.js"), script).unwrap();
    Launch {
        node: program.into(),
        root: dir.into(),
        cwd: dir.into(),
        env: vec![("PATH".into(), "/usr/bin:/bin".into())],
        init: json!({"version": "1.143.0"}),
    }
}

fn perl(dir: &Path, rest: &str) -> Launch {
    launch(dir, "/usr/bin/perl", &format!("{SPEAKS}{rest}"))
}

fn alive(pid: u32) -> bool {
    std::process::Command::new("/bin/ps")
        .args(["-o", "pid=", "-p", &pid.to_string()])
        .output()
        .is_ok_and(|o| !String::from_utf8_lossy(&o.stdout).trim().is_empty())
}

#[test]
fn a_host_that_dies_at_once_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let l = launch(dir.path(), "/bin/sh", "echo 'no such module' >&2; exit 3");
    match Host::start(l) {
        Err(StartError::Ended(why)) => assert_eq!(why, "no such module"),
        Err(e) => panic!("{e}"),
        Ok(_) => panic!("it started"),
    }
    let mut l = launch(dir.path(), "/bin/sh", "");
    l.node = "/nonexistent/node".into();
    assert!(matches!(Host::start(l), Err(StartError::Io(_))));
}

#[test]
fn a_call_is_answered_and_the_environment_is_only_what_was_given() {
    let dir = tempfile::tempdir().unwrap();
    // Answers the first call with its environment's names, the next with an error.
    let l = perl(
        dir.path(),
        r#"
my $n = 0;
while (1) {
    my $m = get(); my ($k, $req) = unpack('CN', $m);
    next if $k > 4;
    if ($n++ == 0) { my $j = '["' . join('","', sort keys %ENV) . '"]'; put(pack('CNN', 9, $req, length $j) . $j); }
    else { my $j = '{"message":"not today"}'; put(pack('CNN', 11, $req, length $j) . $j); }
}"#,
    );
    let (host, _events) = Host::start(l).unwrap();
    let args = || vec![Arg::Json(json!("*")), Arg::Json(json!(0))];
    let names = block_on(host.call("ExtHostExtensionService", "$activateByEvent", args()));
    let Ok(Reply::Json(names)) = names else {
        panic!("{names:?}");
    };
    let names: Vec<&str> = names
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(names.contains(&"PATH"), "{names:?}");
    assert!(
        !names.contains(&"HOME") && !names.contains(&"CARGO"),
        "{names:?}"
    );
    let failed = block_on(host.call("ExtHostExtensionService", "$activateByEvent", args()));
    assert_eq!(failed.unwrap_err().to_string(), "not today");
    assert_eq!(
        block_on(host.call("ExtHostNothing", "$a", vec![])),
        Err(CallError::NoSuchActor("ExtHostNothing".into()))
    );
}

#[test]
fn an_extensions_call_arrives_and_one_nobody_answers_still_returns() {
    let dir = tempfile::tempdir().unwrap();
    // Group 10 is MainThreadCommands. Prints nothing; passes what came back on as a new call.
    let l = perl(
        dir.path(),
        r#"
sub ask { my ($req, $name) = @_; my $a = '["x"]'; put(pack('CNCC', 1, $req, 10, length $name) . $name . pack('N', length $a) . $a); }
ask(1, '$first'); ask(2, '$second');
my %kind;
while (keys %kind < 2) { my ($k, $req) = unpack('CN', get()); $kind{$req} = $k if $k > 6; }
ask(3, "\$first$kind{1}second$kind{2}");
get() while 1;"#,
    );
    let (_host, events) = Host::start(l).unwrap();
    let next = || match events.recv_blocking() {
        Ok(Event::Request(r)) => r,
        _ => panic!("no request"),
    };
    let first = next();
    assert_eq!(
        (first.actor, &*first.method),
        ("MainThreadCommands", "$first")
    );
    assert_eq!(first.args, [Arg::Json(json!("x"))]);
    first.responder.reply(Reply::Json(json!(true)));
    drop(next());
    assert_eq!(
        next().method,
        "$first9second7",
        "an answer, and an empty one"
    );
}

#[test]
fn a_host_that_ends_ends_every_wait_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let (host, events) = Host::start(perl(dir.path(), "get(); exit 1;")).unwrap();
    let call = host.call("ExtHostCommands", "$executeContributedCommand", vec![]);
    assert_eq!(block_on(call), Err(CallError::Closed));
    assert!(matches!(events.recv_blocking(), Ok(Event::Closed)));
    let late = host.call("ExtHostCommands", "$executeContributedCommand", vec![]);
    assert_eq!(block_on(late), Err(CallError::Closed), "and later calls");
}

#[test]
fn dropping_the_host_stops_it_even_when_it_will_not_go() {
    let dir = tempfile::tempdir().unwrap();
    let stubborn = "$SIG{TERM} = 'IGNORE'; while (1) { sleep 1; }";
    let (host, _events) = Host::start(perl(dir.path(), stubborn)).unwrap();
    let pid = host.pid().unwrap();
    assert!(alive(pid));
    let dropped = Instant::now();
    drop(host);
    assert!(
        dropped.elapsed() < Duration::from_millis(500),
        "nobody waits"
    );
    while alive(pid) {
        assert!(dropped.elapsed() < Duration::from_secs(20), "still there");
        std::thread::sleep(Duration::from_millis(20));
    }
}
