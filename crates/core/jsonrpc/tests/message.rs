use nv_jsonrpc::{Message, ParseError, RequestId, RpcError};
use serde_json::json;

#[test]
fn requests_notifications_and_responses_parse() {
    assert_eq!(
        Message::parse(
            r#"{"jsonrpc":"2.0","id":3,"method":"fs/read_text_file","params":{"path":"/a"}}"#
        ),
        Ok(Message::Request {
            id: RequestId::Number(3),
            method: "fs/read_text_file".into(),
            params: json!({"path": "/a"}),
        })
    );
    assert_eq!(
        Message::parse(r#"{"jsonrpc":"2.0","method":"session/update"}"#),
        Ok(Message::Notification {
            method: "session/update".into(),
            params: serde_json::Value::Null,
        })
    );
    assert_eq!(
        Message::parse(r#"{"jsonrpc":"2.0","id":"a-1","result":{"ok":true}}"#),
        Ok(Message::Response {
            id: RequestId::Str("a-1".into()),
            result: Ok(json!({"ok": true})),
        })
    );
    assert_eq!(
        Message::parse(
            r#"{"jsonrpc":"2.0","id":0,"error":{"code":-32000,"message":"Authentication required"}}"#
        ),
        Ok(Message::Response {
            id: RequestId::Number(0),
            result: Err(RpcError::new(-32000, "Authentication required")),
        })
    );
}

#[test]
fn a_null_result_is_a_result() {
    assert_eq!(
        Message::parse(r#"{"jsonrpc":"2.0","id":1,"result":null}"#),
        Ok(Message::Response {
            id: RequestId::Number(1),
            result: Ok(serde_json::Value::Null),
        })
    );
}

#[test]
fn junk_is_an_error_not_a_panic() {
    assert!(matches!(
        Message::parse("Loading model..."),
        Err(ParseError::NotJson(_))
    ));
    assert_eq!(Message::parse("[1,2]"), Err(ParseError::NotAnObject));
    assert_eq!(
        Message::parse(r#"{"jsonrpc":"2.0"}"#),
        Err(ParseError::Unrecognized)
    );
    assert_eq!(Message::parse(r#"{"id":1}"#), Err(ParseError::Unrecognized));
    // A malformed error object still completes the request, as an internal error.
    assert!(matches!(
        Message::parse(r#"{"id":1,"error":"boom"}"#),
        Ok(Message::Response {
            result: Err(RpcError { code: -32603, .. }),
            ..
        })
    ));
}

#[test]
fn lines_round_trip() {
    for m in [
        Message::Request {
            id: RequestId::Number(7),
            method: "session/prompt".into(),
            params: json!({"sessionId": "s", "prompt": [{"type": "text", "text": "hi\nthere"}]}),
        },
        Message::Notification {
            method: "session/cancel".into(),
            params: json!({"sessionId": "s"}),
        },
        Message::Response {
            id: RequestId::Str("x".into()),
            result: Err(RpcError::method_not_found("foo/bar")),
        },
    ] {
        let line = m.to_line();
        assert!(!line.contains('\n'), "one message per line: {line}");
        assert!(line.contains(r#""jsonrpc":"2.0""#));
        assert_eq!(Message::parse(&line), Ok(m));
    }
}
