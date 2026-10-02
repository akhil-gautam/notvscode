//! Quitting stops the agents' processes (X2-I1): the windows are removed first, which drops
//! the agent panels and so only schedules each agent's stop seconds ahead; the quit itself
//! has to finish it, or an agent that ignores EOF outlives the app.
#![cfg(unix)]
use gpui::TestAppContext;
use nv_jsonrpc::Peer;
use std::{
    process::Command,
    time::{Duration, Instant},
};

fn alive(pid: u32) -> bool {
    Command::new("/bin/ps")
        .args(["-o", "pid=", "-p", &pid.to_string()])
        .output()
        .is_ok_and(|o| !String::from_utf8_lossy(&o.stdout).trim().is_empty())
}

#[gpui::test]
fn quitting_ends_an_agent_that_ignores_eof(cx: &mut TestAppContext) {
    // A fake agent: a shell that ignores the hang-up and stdin's end.
    let mut agent = Command::new("/bin/sh");
    agent.arg("-c").arg("trap '' HUP; sleep 30; true");
    let (peer, rx) = Peer::spawn(agent).expect("spawn the fake agent");
    let pid = peer.pid().expect("pid");
    // What closing the window does to its panel's session.
    drop(peer);
    drop(rx);
    let started = Instant::now();
    let quit = std::cell::Cell::new(false);
    cx.update(|cx| nv_shell::documents::finish_quit_with(cx, |_| quit.set(true)));
    let took = started.elapsed();
    let gone = !alive(pid);
    // Whatever happened, do not leave it behind.
    let _ = Command::new("kill")
        .args(["-KILL", "--", &format!("-{pid}")])
        .stderr(std::process::Stdio::null())
        .status();
    assert!(quit.get());
    assert!(
        gone,
        "the agent's process group is gone when the quit goes on"
    );
    assert!(took < Duration::from_secs(2), "one short grace: {took:?}");
}
