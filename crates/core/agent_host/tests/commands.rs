//! Slash commands: the agent's `available_commands_update` as the panel's `/` menu list.
// Every git this binary runs is isolated from the real config, before `main` (G-03).
mod support;
use nv_acp::schema::v1::{
    AvailableCommand, AvailableCommandInput, AvailableCommandsUpdate, UnstructuredCommandInput,
};
use nv_agent_host::{
    AgentRef, AgentSession, NoDocuments, Status,
    commands::{SlashCommand, complete, filter, from_update},
};
use nv_fake_agent::{Script, Turn, in_process};
use nv_jsonrpc::Peer;
use nv_threads::Thread;
use serde_json::json;
use std::time::{Duration, Instant};

fn cmd(name: &str, description: &str, hint: Option<&str>) -> SlashCommand {
    SlashCommand {
        name: name.into(),
        description: description.into(),
        hint: hint.map(str::to_string),
    }
}

fn all() -> Vec<SlashCommand> {
    vec![
        cmd(
            "compact",
            "Summarize the conversation",
            Some("<instructions>"),
        ),
        cmd("init", "Initialize", None),
        cmd("review", "Review a pull request", None),
    ]
}

fn names(v: Option<Vec<&SlashCommand>>) -> Option<Vec<&str>> {
    v.map(|v| v.into_iter().map(|c| c.name.as_str()).collect())
}

#[test]
fn from_update_keeps_descriptions_and_hints() {
    let update = AvailableCommandsUpdate::new(vec![
        AvailableCommand::new("compact", "Summarize the conversation").input(
            AvailableCommandInput::Unstructured(UnstructuredCommandInput::new("<instructions>")),
        ),
        AvailableCommand::new("init", "Initialize"),
    ]);
    assert_eq!(
        from_update(&update),
        [
            cmd(
                "compact",
                "Summarize the conversation",
                Some("<instructions>")
            ),
            cmd("init", "Initialize", None)
        ]
    );
}

#[test]
fn from_update_sorts_and_drops_empty_names() {
    let update = AvailableCommandsUpdate::new(vec![
        AvailableCommand::new("review", "b"),
        AvailableCommand::new("", "nameless"),
        AvailableCommand::new("  ", "blank"),
        AvailableCommand::new("compact", "a"),
        // A blank hint is no hint.
        AvailableCommand::new("init", "c").input(AvailableCommandInput::Unstructured(
            UnstructuredCommandInput::new(" "),
        )),
    ]);
    assert_eq!(
        from_update(&update),
        [
            cmd("compact", "a", None),
            cmd("init", "c", None),
            cmd("review", "b", None)
        ]
    );
}

#[test]
fn filter_matches_by_prefix_case_insensitively() {
    let all = all();
    assert_eq!(
        names(filter(&all, "/", 1)),
        Some(vec!["compact", "init", "review"])
    );
    assert_eq!(names(filter(&all, "/CO", 3)), Some(vec!["compact"]));
    assert_eq!(names(filter(&all, "/i", 2)), Some(vec!["init"]));
    // No command matches: an empty list (no menu), not "not a command".
    assert_eq!(names(filter(&all, "/x", 2)), Some(vec![]));
}

#[test]
fn filter_is_none_once_a_space_is_typed() {
    let all = all();
    assert_eq!(names(filter(&all, "/compact ", 9)), None);
    assert_eq!(names(filter(&all, "/compact now", 12)), None);
}

#[test]
fn filter_is_none_for_plain_text() {
    let all = all();
    assert_eq!(names(filter(&all, "compact", 7)), None);
    assert_eq!(names(filter(&all, " /compact", 9)), None);
    assert_eq!(names(filter(&all, "", 0)), None);
}

#[test]
fn filter_is_none_when_the_cursor_is_past_the_first_word() {
    let all = all();
    // The cursor in the arguments: no menu, even though the first word is a command.
    assert_eq!(names(filter(&all, "/co now", 6)), None);
    // Back in the first word: the menu, by the whole word.
    assert_eq!(names(filter(&all, "/co now", 2)), Some(vec!["compact"]));
    // Before the slash.
    assert_eq!(names(filter(&all, "/co", 0)), None);
}

#[test]
fn complete_replaces_the_first_word_and_adds_a_space() {
    assert_eq!(complete("/co", "compact"), ("/compact ".to_string(), 9));
    assert_eq!(
        complete("/co   now", "compact"),
        ("/compact now".to_string(), 9)
    );
}

fn fake() -> AgentRef {
    AgentRef {
        id: "fake".into(),
        name: "Fake Agent".into(),
        command: "nv-fake-agent".into(),
    }
}

/// A session whose turns send these steps, by prompt text.
fn session(
    turns: serde_json::Value,
) -> (
    AgentSession,
    async_channel::Receiver<nv_agent_host::Input>,
    tempfile::TempDir,
) {
    let dir = tempfile::tempdir().expect("tempdir");
    let cwd = dir.path().canonicalize().expect("canonical");
    let script = Script {
        turns: serde_json::from_value::<Vec<Turn>>(turns).expect("turns"),
        ..Script::default()
    };
    let (reader, writer) = in_process(script);
    let (peer, peer_rx) = Peer::from_streams(reader, writer);
    let thread = Thread::with_id("t1".into(), cwd.clone(), 1);
    let (session, rx) = AgentSession::connect(fake(), peer, peer_rx, cwd, thread, None);
    (session, rx, dir)
}

fn until(
    s: &mut AgentSession,
    rx: &async_channel::Receiver<nv_agent_host::Input>,
    what: &str,
    done: impl Fn(&AgentSession) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(s) {
        assert!(Instant::now() < deadline, "timed out waiting until {what}");
        match rx.try_recv() {
            Ok(input) => {
                s.handle(input, &mut NoDocuments);
            }
            Err(async_channel::TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(1)),
            Err(async_channel::TryRecvError::Closed) => panic!("inputs closed before {what}"),
        }
    }
}

fn turns() -> serde_json::Value {
    json!([
        {"when": "first", "steps": [{"do": "slash_commands", "commands": [
            {"name": "b", "description": "Bee"},
            {"name": "a", "description": "Ay", "hint": "<what>"}
        ]}]},
        {"when": "second", "steps": [{"do": "slash_commands", "commands": [
            {"name": "c", "description": "See"}
        ]}]}
    ])
}

fn run(s: &mut AgentSession, rx: &async_channel::Receiver<nv_agent_host::Input>, text: &str) {
    s.prompt(text).expect("prompt");
    until(s, rx, "the turn ends", |s| !s.is_busy());
}

#[test]
fn a_new_update_replaces_the_list() {
    let (mut s, rx, _dir) = session(turns());
    until(&mut s, &rx, "the session is ready", |s| {
        s.status() != Status::Starting
    });
    assert!(s.slash_commands().is_empty());
    run(&mut s, &rx, "first");
    assert_eq!(
        s.slash_commands(),
        [cmd("a", "Ay", Some("<what>")), cmd("b", "Bee", None)]
    );
    run(&mut s, &rx, "second");
    assert_eq!(s.slash_commands(), [cmd("c", "See", None)]);
}

#[test]
fn the_thread_still_records_names() {
    let (mut s, rx, _dir) = session(turns());
    until(&mut s, &rx, "the session is ready", |s| {
        s.status() != Status::Starting
    });
    run(&mut s, &rx, "first");
    assert_eq!(s.thread().commands, ["b", "a"]);
    run(&mut s, &rx, "second");
    assert_eq!(s.thread().commands, ["c"]);
}
