//! The real agents installed on this machine, signed in as the user. Never run in CI:
//! `NV_LIVE_AGENTS=1 cargo test -p nv_agent_host --test live -- --ignored --nocapture`.
//! They spend a little of the user's quota (one short prompt per agent).
use nv_agent_host::{AgentSession, NoDocuments, Status};
use nv_agents::{Registry, SearchPath};
use nv_threads::{Entry, Part, Stop, Thread};
use std::time::{Duration, Instant};

/// The user asked for the real agents: the test fuse (`NV_TEST_NO_REAL_AGENTS`, forced for
/// every test by `.cargo/config.toml`) is lifted for this process.
fn enabled() -> bool {
    let on = std::env::var_os("NV_LIVE_AGENTS").is_some_and(|v| v == "1");
    if on {
        nv_agents::allow_real_agents_for_live_tests();
    }
    on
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
        // `NV_LIVE_ONLY=kimi`: that agent alone.
        if std::env::var("NV_LIVE_ONLY").is_ok_and(|only| only != d.spec.id) {
            continue;
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let cwd = dir.path().canonicalize().expect("canonical");
        let thread = Thread::new(cwd.clone(), nv_threads::now_ms());
        let (mut session, rx) =
            AgentSession::spawn(&d.spec, &binary, &path_var, cwd, thread, None).expect("spawn");
        let (mut stop, mut said) = pong(&mut session, &rx);
        // An account can lack the configured default model (Codex): try the next one offered.
        if let Some(Stop::Error { message }) = &stop
            && let Some(other) = other_model(&session)
        {
            println!("{}: {message}; retrying with {other}", d.spec.id);
            session.set_config_option("model", &other);
            (stop, said) = pong(&mut session, &rx);
        }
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

/// Ask for "pong"; returns how the turn ended and what the agent said in it.
fn pong(
    session: &mut AgentSession,
    rx: &async_channel::Receiver<nv_agent_host::Input>,
) -> (Option<Stop>, String) {
    if session
        .prompt("Reply with the single word pong and nothing else. Do not use tools.")
        .is_err()
    {
        return (None, String::new());
    }
    let deadline = Instant::now() + Duration::from_secs(180);
    while session.is_busy() && Instant::now() < deadline {
        match rx.try_recv() {
            Ok(input) => {
                session.handle(input, &mut NoDocuments);
            }
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    let Some(Entry::Agent { parts, stop, .. }) = session.thread().entries.last() else {
        return (None, String::new());
    };
    let said = parts
        .iter()
        .filter_map(|p| match p {
            Part::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    (stop.clone(), said)
}

/// A model the session offers other than the current one.
fn other_model(session: &AgentSession) -> Option<String> {
    let option = session
        .config_options()
        .iter()
        .find(|o| o.id.0.as_ref() == "model")?;
    let json = serde_json::to_value(option).ok()?;
    let current = json["currentValue"].as_str()?;
    json["options"]
        .as_array()?
        .iter()
        .filter_map(|o| o["value"].as_str())
        .find(|v| *v != current)
        .map(str::to_string)
}
