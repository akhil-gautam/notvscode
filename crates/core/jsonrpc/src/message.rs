//! JSON-RPC 2.0 messages as they appear on one line of the wire.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::fmt;

/// A request id: agents may use numbers or strings (JSON-RPC allows both).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequestId {
    Number(i64),
    Str(String),
}

impl fmt::Display for RequestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RequestId::Number(n) => write!(f, "{n}"),
            RequestId::Str(s) => write!(f, "{s:?}"),
        }
    }
}

/// A JSON-RPC error object.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, thiserror::Error)]
#[error("{message} ({code})")]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl RpcError {
    pub const PARSE_ERROR: i64 = -32700;
    pub const INVALID_REQUEST: i64 = -32600;
    pub const METHOD_NOT_FOUND: i64 = -32601;
    pub const INVALID_PARAMS: i64 = -32602;
    pub const INTERNAL_ERROR: i64 = -32603;

    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }
    pub fn method_not_found(method: &str) -> Self {
        Self::new(
            Self::METHOD_NOT_FOUND,
            format!("method not found: {method}"),
        )
    }
    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(Self::INVALID_PARAMS, message)
    }
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(Self::INTERNAL_ERROR, message)
    }
}

/// One parsed line.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Request {
        id: RequestId,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
    Response {
        id: RequestId,
        result: Result<Value, RpcError>,
    },
}

/// Why a line is not a JSON-RPC message.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    #[error("not JSON: {0}")]
    NotJson(String),
    #[error("not a JSON-RPC object")]
    NotAnObject,
    #[error("neither a request, a notification nor a response")]
    Unrecognized,
}

impl Message {
    /// Parse one line. Missing `params` read as `null`; the `jsonrpc` member is not checked
    /// (some agents omit it).
    pub fn parse(line: &str) -> Result<Message, ParseError> {
        let value: Value =
            serde_json::from_str(line).map_err(|e| ParseError::NotJson(e.to_string()))?;
        let Value::Object(mut obj) = value else {
            return Err(ParseError::NotAnObject);
        };
        let id = obj
            .remove("id")
            .and_then(|v| serde_json::from_value::<RequestId>(v).ok());
        let params = obj.remove("params").unwrap_or(Value::Null);
        match (obj.remove("method"), id) {
            (Some(Value::String(method)), Some(id)) => Ok(Message::Request { id, method, params }),
            (Some(Value::String(method)), None) => Ok(Message::Notification { method, params }),
            (None, Some(id)) => {
                if let Some(error) = obj.remove("error") {
                    let error = serde_json::from_value::<RpcError>(error.clone())
                        .unwrap_or_else(|_| RpcError::internal(error.to_string()));
                    Ok(Message::Response {
                        id,
                        result: Err(error),
                    })
                } else if let Some(result) = obj.remove("result") {
                    Ok(Message::Response {
                        id,
                        result: Ok(result),
                    })
                } else {
                    Err(ParseError::Unrecognized)
                }
            }
            _ => Err(ParseError::Unrecognized),
        }
    }

    /// The line to write (without the trailing newline).
    pub fn to_line(&self) -> String {
        let mut obj = Map::new();
        obj.insert("jsonrpc".into(), json!("2.0"));
        match self {
            Message::Request { id, method, params } => {
                obj.insert("id".into(), json!(id));
                obj.insert("method".into(), json!(method));
                if !params.is_null() {
                    obj.insert("params".into(), params.clone());
                }
            }
            Message::Notification { method, params } => {
                obj.insert("method".into(), json!(method));
                if !params.is_null() {
                    obj.insert("params".into(), params.clone());
                }
            }
            Message::Response { id, result } => {
                obj.insert("id".into(), json!(id));
                match result {
                    Ok(v) => obj.insert("result".into(), v.clone()),
                    Err(e) => obj.insert("error".into(), json!(e)),
                };
            }
        }
        Value::Object(obj).to_string()
    }
}
