//! The calls inside the frames (`rpcProtocol.ts`): a kind, the call's number, and what it carries.
use serde_json::Value;

/// One argument of a call.
#[derive(Debug, Clone, PartialEq)]
pub enum Arg {
    Json(Value),
    Bytes(Vec<u8>),
    /// JSON that names its byte arrays as `{"$$ref$$": index}`.
    JsonWithBuffers(Value, Vec<Vec<u8>>),
    Undefined,
}

impl Arg {
    /// The JSON of the argument; `null` for what has none.
    pub fn json(&self) -> &Value {
        match self {
            Arg::Json(v) | Arg::JsonWithBuffers(v, _) => v,
            Arg::Bytes(_) | Arg::Undefined => &Value::Null,
        }
    }
}

/// What a call returned.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    Empty,
    Json(Value),
    Bytes(Vec<u8>),
    JsonWithBuffers(Value, Vec<Vec<u8>>),
    /// It failed: VS Code's serialized error, if it sent one.
    Error(Option<Value>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Request {
        req: u32,
        actor: u8,
        method: String,
        args: Vec<Arg>,
        /// The callee gets a cancellation token, and [`Message::Cancel`] may follow.
        cancellable: bool,
    },
    /// The other side has the request and is working on it.
    Acknowledged(u32),
    Cancel(u32),
    Reply(u32, Reply),
}

#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    #[error("the message ends too early")]
    Short,
    #[error("unknown {what} {value}")]
    Unknown { what: &'static str, value: u8 },
    #[error("not text: {0}")]
    Text(#[from] std::str::Utf8Error),
    #[error("not JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("the arguments are not a list")]
    NotAList,
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], DecodeError> {
        let (head, rest) = self.0.split_at_checked(n).ok_or(DecodeError::Short)?;
        self.0 = rest;
        Ok(head)
    }

    fn byte(&mut self) -> Result<u8, DecodeError> {
        Ok(self.take(1)?[0])
    }

    fn word(&mut self) -> Result<u32, DecodeError> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn long(&mut self) -> Result<&'a [u8], DecodeError> {
        let n = self.word()? as usize;
        self.take(n)
    }

    fn json(&mut self) -> Result<Value, DecodeError> {
        Ok(serde_json::from_slice(self.long()?)?)
    }

    fn json_with_buffers(&mut self) -> Result<(Value, Vec<Vec<u8>>), DecodeError> {
        let count = self.word()?;
        let value = self.json()?;
        // Collected one by one: a false count runs out of bytes, it does not reserve memory.
        let mut buffers = Vec::new();
        for _ in 0..count {
            buffers.push(self.long()?.to_vec());
        }
        Ok((value, buffers))
    }
}

fn long(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend((bytes.len() as u32).to_be_bytes());
    out.extend(bytes);
}

fn json_with_buffers(out: &mut Vec<u8>, value: &Value, buffers: &[Vec<u8>]) {
    out.extend((buffers.len() as u32).to_be_bytes());
    long(out, value.to_string().as_bytes());
    for b in buffers {
        long(out, b);
    }
}

impl Message {
    pub fn encode(&self) -> Vec<u8> {
        let head = |kind: u8, req: &u32| {
            let mut out = vec![kind];
            out.extend(req.to_be_bytes());
            out
        };
        match self {
            Message::Request {
                req,
                actor,
                method,
                args,
                cancellable,
            } => {
                let simple = args.iter().all(|a| matches!(a, Arg::Json(_)));
                let kind = if simple { 1 } else { 3 } + u8::from(*cancellable);
                let mut out = head(kind, req);
                out.push(*actor);
                out.push(method.len() as u8);
                out.extend(method.as_bytes());
                if simple {
                    let list = Value::Array(args.iter().map(|a| a.json().clone()).collect());
                    long(&mut out, list.to_string().as_bytes());
                    return out;
                }
                out.push(args.len() as u8);
                for arg in args {
                    match arg {
                        Arg::Json(v) => {
                            out.push(1);
                            long(&mut out, v.to_string().as_bytes());
                        }
                        Arg::Bytes(b) => {
                            out.push(2);
                            long(&mut out, b);
                        }
                        Arg::JsonWithBuffers(v, b) => {
                            out.push(3);
                            json_with_buffers(&mut out, v, b);
                        }
                        Arg::Undefined => out.push(4),
                    }
                }
                out
            }
            Message::Acknowledged(req) => head(5, req),
            Message::Cancel(req) => head(6, req),
            Message::Reply(req, Reply::Empty) => head(7, req),
            Message::Reply(req, Reply::Bytes(b)) => {
                let mut out = head(8, req);
                long(&mut out, b);
                out
            }
            Message::Reply(req, Reply::Json(v)) => {
                let mut out = head(9, req);
                long(&mut out, v.to_string().as_bytes());
                out
            }
            Message::Reply(req, Reply::JsonWithBuffers(v, b)) => {
                let mut out = head(10, req);
                json_with_buffers(&mut out, v, b);
                out
            }
            Message::Reply(req, Reply::Error(Some(v))) => {
                let mut out = head(11, req);
                long(&mut out, v.to_string().as_bytes());
                out
            }
            Message::Reply(req, Reply::Error(None)) => head(12, req),
        }
    }

    pub fn decode(bytes: &[u8]) -> Result<Message, DecodeError> {
        let mut r = Reader(bytes);
        let kind = r.byte()?;
        let req = r.word()?;
        Ok(match kind {
            1..=4 => {
                let actor = r.byte()?;
                let n = usize::from(r.byte()?);
                let method = std::str::from_utf8(r.take(n)?)?.to_string();
                let args = if kind <= 2 {
                    match r.json()? {
                        Value::Array(list) => list.into_iter().map(Arg::Json).collect(),
                        _ => return Err(DecodeError::NotAList),
                    }
                } else {
                    let count = r.byte()?;
                    let mut args = Vec::with_capacity(usize::from(count));
                    for _ in 0..count {
                        args.push(match r.byte()? {
                            1 => Arg::Json(r.json()?),
                            2 => Arg::Bytes(r.long()?.to_vec()),
                            3 => {
                                let (v, b) = r.json_with_buffers()?;
                                Arg::JsonWithBuffers(v, b)
                            }
                            4 => Arg::Undefined,
                            value => {
                                let what = "argument kind";
                                return Err(DecodeError::Unknown { what, value });
                            }
                        });
                    }
                    args
                };
                Message::Request {
                    req,
                    actor,
                    method,
                    args,
                    cancellable: kind % 2 == 0,
                }
            }
            5 => Message::Acknowledged(req),
            6 => Message::Cancel(req),
            7 => Message::Reply(req, Reply::Empty),
            8 => Message::Reply(req, Reply::Bytes(r.long()?.to_vec())),
            9 => Message::Reply(req, Reply::Json(r.json()?)),
            10 => {
                let (v, b) = r.json_with_buffers()?;
                Message::Reply(req, Reply::JsonWithBuffers(v, b))
            }
            11 => Message::Reply(req, Reply::Error(Some(r.json()?))),
            12 => Message::Reply(req, Reply::Error(None)),
            value => {
                let what = "message kind";
                return Err(DecodeError::Unknown { what, value });
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn request(args: Vec<Arg>, cancellable: bool) -> Message {
        Message::Request {
            req: 258,
            actor: 91,
            method: "$stat".into(),
            args,
            cancellable,
        }
    }

    fn all() -> Vec<Message> {
        let refs = json!({"data": {"$$ref$$": 0}});
        vec![
            request(vec![], false),
            request(
                vec![Arg::Json(json!({"path": "/é"})), Arg::Json(json!(null))],
                true,
            ),
            request(
                vec![
                    Arg::Json(json!(1)),
                    Arg::Bytes(vec![0, 255]),
                    Arg::JsonWithBuffers(refs.clone(), vec![b"x".to_vec(), vec![]]),
                    Arg::Undefined,
                ],
                true,
            ),
            Message::Acknowledged(1),
            Message::Cancel(2),
            Message::Reply(3, Reply::Empty),
            Message::Reply(4, Reply::Bytes(vec![1, 2, 3])),
            Message::Reply(5, Reply::Json(json!([1, "two"]))),
            Message::Reply(6, Reply::JsonWithBuffers(refs, vec![vec![7]])),
            Message::Reply(7, Reply::Error(Some(json!({"message": "no"})))),
            Message::Reply(8, Reply::Error(None)),
        ]
    }

    #[test]
    fn every_kind_of_message_comes_back_as_it_was() {
        for m in all() {
            assert_eq!(Message::decode(&m.encode()).unwrap(), m);
        }
    }

    #[test]
    fn the_bytes_are_those_vs_code_writes() {
        // `MessageIO.serializeRequest(1, 2, "$a", [true])`.
        let m = Message::Request {
            req: 1,
            actor: 2,
            method: "$a".into(),
            args: vec![Arg::Json(json!(true))],
            cancellable: false,
        };
        assert_eq!(m.encode(), b"\x01\0\0\0\x01\x02\x02$a\0\0\0\x06[true]");
    }

    #[test]
    fn a_message_cut_short_or_unknown_is_an_error_never_a_panic() {
        for m in all() {
            let bytes = m.encode();
            for n in 0..bytes.len() {
                assert!(Message::decode(&bytes[..n]).is_err(), "{m:?} cut at {n}");
            }
        }
        assert!(Message::decode(&[99, 0, 0, 0, 1]).is_err());
        // A count of four thousand million buffers, and none there.
        assert!(Message::decode(b"\x0a\0\0\0\x01\xff\xff\xff\xff\0\0\0\x02{}").is_err());
    }
}
