//! The peer over in-memory pipes, with a scripted other side on a thread.
use futures::executor::block_on;
use nv_jsonrpc::{CONNECTION_CLOSED, CallError, Incoming, Message, Peer, RequestId, RpcError};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, PipeReader, PipeWriter, Write, pipe},
    thread,
    time::Duration,
    time::Instant,
};

/// The far end of a peer: reads what the peer writes, writes what the peer reads.
struct Remote {
    lines: std::io::Lines<BufReader<PipeReader>>,
    out: PipeWriter,
}

impl Remote {
    fn recv(&mut self) -> Message {
        let line = self.lines.next().expect("peer wrote a line").unwrap();
        Message::parse(&line).expect("peer writes JSON-RPC")
    }
    fn send(&mut self, line: &str) {
        self.out.write_all(line.as_bytes()).unwrap();
        self.out.write_all(b"\n").unwrap();
        self.out.flush().unwrap();
    }
}

fn connect() -> (Peer, async_channel::Receiver<Incoming>, Remote) {
    let (peer_in, remote_out) = pipe().unwrap();
    let (remote_in, peer_out) = pipe().unwrap();
    let (peer, rx) = Peer::from_streams(peer_in, peer_out);
    let remote = Remote {
        lines: BufReader::new(remote_in).lines(),
        out: remote_out,
    };
    (peer, rx, remote)
}

fn next(rx: &async_channel::Receiver<Incoming>) -> Incoming {
    rx.recv_blocking().expect("an incoming event")
}

#[test]
fn requests_complete_with_their_responses() {
    let (peer, _rx, mut remote) = connect();
    let server = thread::spawn(move || {
        for _ in 0..2 {
            let Message::Request { id, method, params } = remote.recv() else {
                panic!("expected a request")
            };
            let reply = Message::Response {
                id,
                result: Ok(json!({ "method": method, "echo": params })),
            };
            remote.send(&reply.to_line());
        }
        remote
    });
    let a = peer.request("initialize", json!({"protocolVersion": 1}));
    let b = peer.request("session/new", json!({"cwd": "/tmp"}));
    assert_eq!(
        block_on(b).unwrap(),
        json!({"method": "session/new", "echo": {"cwd": "/tmp"}})
    );
    assert_eq!(
        block_on(a).unwrap(),
        json!({"method": "initialize", "echo": {"protocolVersion": 1}})
    );
    server.join().unwrap();
}

#[test]
fn error_responses_fail_the_request() {
    let (peer, _rx, mut remote) = connect();
    let pending = peer.request("authenticate", Value::Null);
    let Message::Request { id, .. } = remote.recv() else {
        panic!()
    };
    remote.send(&format!(
        r#"{{"jsonrpc":"2.0","id":{id},"error":{{"code":-32000,"message":"Authentication required"}}}}"#
    ));
    assert_eq!(
        block_on(pending),
        Err(CallError::Rpc(RpcError::new(
            -32000,
            "Authentication required"
        )))
    );
}

#[test]
fn incoming_requests_are_answered_through_their_responder() {
    let (_peer, rx, mut remote) = connect();
    remote.send(
        r#"{"jsonrpc":"2.0","id":"r1","method":"fs/read_text_file","params":{"path":"/a.rs"}}"#,
    );
    let Incoming::Request {
        method,
        params,
        responder,
    } = next(&rx)
    else {
        panic!("expected a request")
    };
    assert_eq!(method, "fs/read_text_file");
    assert_eq!(params, json!({"path": "/a.rs"}));
    assert_eq!(responder.id(), &RequestId::Str("r1".into()));
    responder.respond(Ok(json!({"content": "fn main() {}\n"})));
    assert_eq!(
        remote.recv(),
        Message::Response {
            id: RequestId::Str("r1".into()),
            result: Ok(json!({"content": "fn main() {}\n"})),
        }
    );
}

#[test]
fn a_dropped_responder_answers_with_an_error() {
    let (_peer, rx, mut remote) = connect();
    remote.send(r#"{"jsonrpc":"2.0","id":9,"method":"session/request_permission","params":{}}"#);
    drop(next(&rx));
    let Message::Response { id, result } = remote.recv() else {
        panic!()
    };
    assert_eq!(id, RequestId::Number(9));
    assert_eq!(result.unwrap_err().code, RpcError::INTERNAL_ERROR);
}

#[test]
fn in_band_responses_arrive_after_everything_sent_before_them() {
    let (peer, rx, mut remote) = connect();
    let id = peer.send_request("session/prompt", json!({"sessionId": "s"}));
    let Message::Request { id: wire_id, .. } = remote.recv() else {
        panic!()
    };
    assert_eq!(wire_id, id);
    remote.send(r#"{"jsonrpc":"2.0","method":"session/update","params":{"n":1}}"#);
    remote.send(r#"{"jsonrpc":"2.0","method":"session/update","params":{"n":2}}"#);
    remote.send(&format!(
        r#"{{"jsonrpc":"2.0","id":{id},"result":{{"stopReason":"end_turn"}}}}"#
    ));
    let mut seen = Vec::new();
    for _ in 0..3 {
        match next(&rx) {
            Incoming::Notification { params, .. } => seen.push(params["n"].to_string()),
            Incoming::Response { id: rid, result } => {
                assert_eq!(rid, id);
                assert_eq!(result.unwrap(), json!({"stopReason": "end_turn"}));
                seen.push("response".into());
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(seen, ["1", "2", "response"]);
}

#[test]
fn junk_lines_are_skipped_and_counted() {
    let (_peer, rx, mut remote) = connect();
    remote.send("Starting agent v1.2...");
    remote.send("");
    remote.send(r#"{"jsonrpc":"2.0","method":"session/update","params":{}}"#);
    remote.send("[1,2,3]");
    drop(remote);
    assert!(matches!(next(&rx), Incoming::Notification { .. }));
    let Incoming::Closed(info) = next(&rx) else {
        panic!("expected Closed")
    };
    assert_eq!(info.malformed_lines, 2);
    assert_eq!(info.exit, None);
    assert_eq!(info.stderr_tail, "");
}

#[test]
fn closing_fails_every_pending_request() {
    let (peer, rx, mut remote) = connect();
    let pending = peer.request("session/new", Value::Null);
    let in_band = peer.send_request("session/prompt", Value::Null);
    remote.recv();
    remote.recv();
    drop(remote);
    assert_eq!(block_on(pending), Err(CallError::Closed));
    let Incoming::Response { id, result } = next(&rx) else {
        panic!("expected the in-band failure first")
    };
    assert_eq!(id, in_band);
    assert_eq!(result.unwrap_err().code, CONNECTION_CLOSED);
    assert!(matches!(next(&rx), Incoming::Closed(_)));
    assert!(peer.is_closed());
}

#[test]
fn flush_waits_until_everything_sent_is_written() {
    let (peer, _rx, mut remote) = connect();
    // More than a pipe holds: the writer blocks until the other side reads.
    let big = "x".repeat(1024);
    for _ in 0..200 {
        peer.notify("log", json!(big));
    }
    assert!(!peer.flush(Duration::from_millis(50)));
    let reader = thread::spawn(move || {
        for _ in 0..200 {
            remote.recv();
        }
    });
    assert!(peer.flush(Duration::from_secs(5)));
    reader.join().unwrap();
}

#[test]
fn requests_after_close_fail_at_once() {
    let (peer, rx, remote) = connect();
    drop(remote);
    assert!(matches!(next(&rx), Incoming::Closed(_)));
    // The reader marks the peer closed before sending `Closed`.
    assert!(peer.is_closed());
    assert_eq!(
        block_on(peer.request("x", Value::Null)),
        Err(CallError::Closed)
    );
    let id = peer.send_request("y", Value::Null);
    let Incoming::Response { id: rid, result } =
        rx.recv_blocking().expect("the failure is delivered")
    else {
        panic!()
    };
    assert_eq!(rid, id);
    assert_eq!(result.unwrap_err().code, CONNECTION_CLOSED);
    // Notifications to a closed peer are dropped silently.
    peer.notify("session/cancel", json!({}));
    thread::sleep(Duration::from_millis(20));
}

#[test]
fn a_request_made_while_closing_is_answered_before_closed_even_on_a_full_channel() {
    let (peer_in, mut remote_out) = pipe().unwrap();
    let (_remote_in, peer_out) = pipe().unwrap();
    // Exactly enough notifications to fill the event channel, then the other side closes:
    // the reader is left holding `Closed` for a full channel.
    for _ in 0..nv_jsonrpc::EVENTS_CAPACITY {
        writeln!(remote_out, r#"{{"jsonrpc":"2.0","method":"tick"}}"#).unwrap();
    }
    drop(remote_out);
    let (peer, rx) = Peer::from_streams(peer_in, peer_out);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !peer.is_closed() {
        assert!(std::time::Instant::now() < deadline, "never closed");
        thread::sleep(Duration::from_millis(5));
    }
    thread::sleep(Duration::from_millis(50));
    let id = peer.send_request("late", Value::Null);
    let mut answered = false;
    loop {
        match rx.recv_blocking().expect("Closed comes") {
            Incoming::Response { id: got, result } if got == id => {
                assert_eq!(result.unwrap_err().code, CONNECTION_CLOSED);
                answered = true;
            }
            Incoming::Closed(_) => break,
            _ => {}
        }
    }
    assert!(answered, "the answer came after Closed, or never");
}

#[test]
fn a_long_stalled_receiver_still_gets_the_answer_before_closed() {
    let (peer_in, mut remote_out) = pipe().unwrap();
    let (_remote_in, peer_out) = pipe().unwrap();
    for _ in 0..nv_jsonrpc::EVENTS_CAPACITY {
        writeln!(remote_out, r#"{{"jsonrpc":"2.0","method":"tick"}}"#).unwrap();
    }
    drop(remote_out);
    let (peer, rx) = Peer::from_streams(peer_in, peer_out);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !peer.is_closed() {
        assert!(std::time::Instant::now() < deadline, "never closed");
        thread::sleep(Duration::from_millis(5));
    }
    let id = peer.send_request("late", Value::Null);
    // Held but not drained long enough for the reader to back off all the way.
    thread::sleep(Duration::from_millis(500));
    let drained = std::time::Instant::now();
    let mut answered = false;
    loop {
        match rx.recv_blocking().expect("Closed comes") {
            Incoming::Response { id: got, result } if got == id => {
                assert_eq!(result.unwrap_err().code, CONNECTION_CLOSED);
                answered = true;
            }
            Incoming::Closed(_) => break,
            _ => {}
        }
    }
    assert!(answered, "the answer came after Closed, or never");
    assert!(
        drained.elapsed() < Duration::from_secs(1),
        "once drained, the rest comes promptly"
    );
}

#[test]
fn outbound_queue_byte_cap_closes_peer_without_blocking_sender() {
    use std::io::Read;
    let (peer_in, remote_out) = pipe().unwrap();
    let (remote_in, peer_out) = pipe().unwrap();
    let (peer, _rx) = Peer::from_streams(peer_in, peer_out);
    // Hold `remote_in` open but never read it during the flood: the OS pipe fills and
    // the writer thread blocks on write_all. `remote_out` keeps the peer's reader alive.
    let mut remote_in = remote_in;
    let _keep_remote_out = remote_out;

    let started = Instant::now();
    let pad = "x".repeat(2 * 1024 * 1024);
    for _ in 0..80 {
        peer.notify("flood", json!({ "pad": pad }));
    }
    let send_elapsed = started.elapsed();
    assert!(
        send_elapsed < Duration::from_secs(2),
        "sender blocked for {send_elapsed:?} on a slow peer"
    );

    // After overflow the peer closes its outgoing stream (dropping queued lines).
    let drain = thread::spawn(move || {
        let mut total = 0u64;
        let mut buf = [0u8; 65536];
        loop {
            match remote_in.read(&mut buf) {
                Ok(0) | Err(_) => return total,
                Ok(n) => total += n as u64,
            }
        }
    });
    let deadline = Instant::now() + Duration::from_secs(3);
    while !drain.is_finished() {
        assert!(
            Instant::now() < deadline,
            "peer did not close its outgoing stream on queue overflow"
        );
        thread::sleep(Duration::from_millis(10));
    }
    let written = drain.join().unwrap();
    assert!(
        written < 32 * 1024 * 1024,
        "expected queued lines dropped on overflow, got {written} bytes written"
    );
    let fstart = Instant::now();
    let flushed = peer.flush(Duration::from_millis(300));
    assert!(
        !flushed && fstart.elapsed() < Duration::from_millis(500),
        "writer exited on overflow"
    );
}
