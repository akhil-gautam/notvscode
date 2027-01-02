//! The outer layer (`ipc.net.ts`): 13 bytes of header, then the message.

const HEADER: usize = 13;
/// No message is near this; a longer one means the stream is not what we think it is.
pub const MAX_FRAME: usize = 256 * 1024 * 1024;

pub const REGULAR: u8 = 1;
pub const ACK: u8 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub kind: u8,
    pub id: u32,
    /// The last frame the sender has received.
    pub ack: u32,
    pub data: Vec<u8>,
}

impl Frame {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER + self.data.len());
        out.push(self.kind);
        out.extend(self.id.to_be_bytes());
        out.extend(self.ack.to_be_bytes());
        out.extend((self.data.len() as u32).to_be_bytes());
        out.extend(&self.data);
        out
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("a frame of {0} bytes is longer than any message")]
pub struct TooLong(pub usize);

/// Cuts a byte stream into frames.
#[derive(Default)]
pub struct Decoder {
    buf: Vec<u8>,
    /// How much of `buf` has been handed out.
    at: usize,
}

impl Decoder {
    pub fn push(&mut self, bytes: &[u8]) {
        if self.at > 0 {
            self.buf.drain(..self.at);
            self.at = 0;
        }
        self.buf.extend_from_slice(bytes);
    }

    /// The next whole frame, if it has arrived.
    pub fn next_frame(&mut self) -> Result<Option<Frame>, TooLong> {
        let rest = &self.buf[self.at..];
        let Some((head, body)) = rest.split_at_checked(HEADER) else {
            return Ok(None);
        };
        let word = |i: usize| u32::from_be_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]);
        let len = word(9) as usize;
        if len > MAX_FRAME {
            return Err(TooLong(len));
        }
        let Some(data) = body.get(..len) else {
            return Ok(None);
        };
        let frame = Frame {
            kind: head[0],
            id: word(1),
            ack: word(5),
            data: data.to_vec(),
        };
        self.at += HEADER + len;
        Ok(Some(frame))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(id: u32, data: &[u8]) -> Frame {
        Frame {
            kind: REGULAR,
            id,
            ack: 7,
            data: data.to_vec(),
        }
    }

    #[test]
    fn frames_come_back_however_the_stream_is_cut() {
        let want = [frame(1, b"one"), frame(2, b""), frame(3, &[9; 300])];
        let bytes: Vec<u8> = want.iter().flat_map(Frame::encode).collect();
        for piece in [1, 2, 13, 14, 100, bytes.len()] {
            let (mut d, mut got) = (Decoder::default(), Vec::new());
            for part in bytes.chunks(piece) {
                d.push(part);
                while let Some(f) = d.next_frame().unwrap() {
                    got.push(f);
                }
            }
            assert_eq!(got, want, "in pieces of {piece}");
        }
    }

    #[test]
    fn a_length_no_message_has_is_refused_before_it_is_read() {
        let mut d = Decoder::default();
        d.push(&[1, 0, 0, 0, 1, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]);
        assert_eq!(d.next_frame(), Err(TooLong(u32::MAX as usize)));
    }
}
