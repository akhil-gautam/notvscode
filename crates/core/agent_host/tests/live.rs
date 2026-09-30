//! The real agents installed on this machine, signed in as the user. Never run in CI:
//! `NV_LIVE_AGENTS=1 cargo test -p nv_agent_host --test live -- --ignored --nocapture`.
//! They spend a little of the user's quota (one short prompt per agent).
use nv_agent_host::{AgentSession, NoDocuments, Status};
use nv_agents::{Protocol, Registry, SearchPath};
use nv_threads::{Entry, Part, Stop, Thread};
use std::time::{Duration, Instant};

fn enabled() -> bool {
    std::env::var_os("NV_LIVE_AGENTS").is_some_and(|v| v == "1")
}

#[test]
#[ignore = "runs the user's installed agents; set NV_LIVE_AGENTS=1"]
fn installed_agents_are_detected() {
    if !enabled() {
        return;
    }
    let search = SearchPath::detect(Duration::from_secs(5));
    for d in Registry::default().detect(&search, Duration::from_secs(20)) {
        println!(
            "{:<9} {:<50} {}",
            d.spec.id,
            d.binary
                .as_deref()
                .map(|b| b.display().to_string())
                .unwrap_or_else(|| "not installed".into()),
            d.version.as_deref().unwrap_or("-")
        );
        if d.installed() {
            assert!(d.version.is_some(), "{} --version", d.spec.id);
        }
    }
}

/// Each installed agent answers one prompt, or fails with a notice the user can act on
/// (a CLI that is not signed in, a plan that does not allow it).
#[test]
#[ignore = "runs the user's installed agents; set NV_LIVE_AGENTS=1"]
fn installed_agents_answer_a_prompt() {
    if !enabled() {
        return;
    }
    let search = SearchPath::detect(Duration::from_secs(5));
    let path_var = search.to_var();
    let registry = Registry::default();
    for d in registry.detect(&search, Duration::from_secs(20)) {
        let Some(binary) = d.binary.clone() else {
            continue;
        };
        if d.spec.protocol == Protocol::CodexAppServer {
            continue;
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let cwd = dir.path().canonicalize().expect("canonical");
        let thread = Thread::new(cwd.clone(), nv_threads::now_ms());
        let (mut session, rx) =
            AgentSession::spawn(&d.spec, &binary, &path_var, cwd, thread, None).expect("spawn");
        session
            .prompt("Reply with the single word pong and nothing else. Do not use tools.")
            .expect("prompt");
        let deadline = Instant::now() + Duration::from_secs(180);
        while session.is_busy() && Instant::now() < deadline {
            match rx.try_recv() {
                Ok(input) => {
                    session.handle(input, &mut NoDocuments);
                }
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        let t = session.thread();
        let said: String = t
            .entries
            .iter()
            .filter_map(|e| match e {
                Entry::Agent { parts, .. } => Some(parts),
                _ => None,
            })
            .flatten()
            .filter_map(|p| match p {
                Part::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        let stop = t.entries.iter().rev().find_map(|e| match e {
            Entry::Agent { stop, .. } => stop.clone(),
            _ => None,
        });
        println!("{}: {:?} {stop:?} {said:?}", d.spec.id, session.status());
        match stop {
            Some(Stop::EndTurn) => assert!(said.to_lowercase().contains("pong"), "{said:?}"),
            Some(Stop::Error { message }) => {
                println!("{} could not answer: {message}", d.spec.id);
                assert!(!message.is_empty());
            }
            other => panic!("{}: turn did not end cleanly: {other:?}", d.spec.id),
        }
        session.shutdown();
        if session.status() != Status::Closed {
            let deadline = Instant::now() + Duration::from_secs(5);
            while session.status() != Status::Closed && Instant::now() < deadline {
                if let Ok(input) = rx.try_recv() {
                    session.handle(input, &mut NoDocuments);
                } else {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
    }
}
