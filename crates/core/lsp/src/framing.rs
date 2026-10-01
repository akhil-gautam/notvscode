//! A resynchronising reader for a server's stdout, placed in front of `async-lsp`'s loop.
//!
//! `async-lsp` ends the connection on the first bad header line, bad `Content-Length` or
//! body that is not a JSON-RPC message, and allocates whatever length the header says. A
//! server that prints a banner on stdout, or a bug that corrupts one frame, must not take
//! the connection (and its editor features) down. [`Resync`] reads frames itself, drops
//! what it cannot use (logging it), looks for the next `Content-Length:` header and hands
//! the loop only well-formed frames.
use std::io::Read;

/// The largest message body accepted; a bigger one is skipped.
pub const MAX_BODY: usize = 64 * 1024 * 1024;
/// The longest header block (`Content-Length` and friends) read before resyncing.
const MAX_HEADER: usize = 1024;
const HEADER: &[u8] = b"content-length:";
const CHUNK: usize = 16 * 1024;
/// Buffers that grew past this for one frame are cut back between frames.
const PEAK: usize = 1024 * 1024;

pub struct Resync<R> {
    inner: R,
    /// Bytes read from `inner` and not yet consumed.
    input: Vec<u8>,
    pos: usize,
    eof: bool,
    /// The cleaned-up frame being handed out.
    out: Vec<u8>,
    out_pos: usize,
    max_body: usize,
    name: String,
}

impl<R: Read> Resync<R> {
    pub fn new(inner: R, name: &str) -> Self {
        Self::with_limit(inner, name, MAX_BODY)
    }

    pub fn with_limit(inner: R, name: &str, max_body: usize) -> Self {
        Resync {
            inner,
            input: Vec::new(),
            pos: 0,
            eof: false,
            out: Vec::new(),
            out_pos: 0,
            max_body,
            name: name.to_string(),
        }
    }

    /// Reads more input; false at the end of the stream.
    fn fill(&mut self) -> std::io::Result<bool> {
        if self.eof {
            return Ok(false);
        }
        let start = self.input.len();
        self.input.resize(start + CHUNK, 0);
        loop {
            match self.inner.read(&mut self.input[start..]) {
                Ok(0) => {
                    self.input.truncate(start);
                    self.eof = true;
                    return Ok(false);
                }
                Ok(n) => {
                    self.input.truncate(start + n);
                    return Ok(true);
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => {
                    self.input.truncate(start);
                    return Err(e);
                }
            }
        }
    }

    /// Drops what was consumed. Only between frames: while one is being read, the offsets
    /// that rewind to just after its `Content-Length:` must stay valid.
    fn compact(&mut self) {
        if self.pos > CHUNK && self.pos * 2 > self.input.len() {
            self.input.drain(..self.pos);
            self.pos = 0;
        }
        // A big frame leaves its peak capacity behind otherwise.
        if self.input.capacity() > PEAK && self.input.len() < self.input.capacity() / 4 {
            self.input.shrink_to(self.input.len().max(CHUNK) * 2);
        }
        if self.out.capacity() > PEAK && self.out_pos >= self.out.len() {
            self.out = Vec::new();
            self.out_pos = 0;
        }
    }

    fn unread(&self) -> &[u8] {
        &self.input[self.pos..]
    }

    /// Moves to the next `Content-Length:` header (dropping what is before it); `false` at
    /// the end of the stream.
    fn seek_header(&mut self) -> std::io::Result<bool> {
        let mut dropped = 0usize;
        loop {
            // No rewind offset is live while scanning for a header, and a stream with none
            // in it must not be kept whole.
            self.compact();
            if let Some(at) = find_header(self.unread()) {
                dropped += at;
                self.pos += at;
                if dropped > 0 {
                    tracing::warn!(server = %self.name, bytes = dropped, "skipped junk on the language server's stdout");
                }
                return Ok(true);
            }
            // Keep the tail that could start a header.
            let keep = HEADER.len() - 1;
            let unread = self.input.len() - self.pos;
            let drop = unread.saturating_sub(keep);
            dropped += drop;
            self.pos += drop;
            if !self.fill()? {
                return Ok(false);
            }
        }
    }

    /// Parses the header block at `pos` (which starts at `Content-Length:`). `None` when it
    /// is malformed; `pos` is then past the `Content-Length:` token so scanning can resume.
    fn read_header(&mut self) -> std::io::Result<Option<Option<usize>>> {
        let start = self.pos;
        loop {
            let unread = self.unread();
            if let Some(end) = find_blank_line(unread) {
                let block = &unread[..end.0];
                let parsed = parse_header_block(block);
                if parsed.is_some() {
                    self.pos += end.1;
                } else {
                    self.pos = start + HEADER.len();
                }
                return Ok(Some(parsed));
            }
            if unread.len() > MAX_HEADER {
                self.pos = start + HEADER.len();
                return Ok(Some(None));
            }
            if !self.fill()? {
                return Ok(None);
            }
        }
    }

    /// Produces the next well-formed frame into `out`; `false` at the end of the stream.
    fn next_frame(&mut self) -> std::io::Result<bool> {
        self.compact();
        loop {
            if !self.seek_header()? {
                return Ok(false);
            }
            let start = self.pos;
            let Some(header) = self.read_header()? else {
                return Ok(false);
            };
            let Some(len) = header else {
                tracing::warn!(server = %self.name, "bad header from the language server");
                continue;
            };
            if len > self.max_body {
                tracing::warn!(server = %self.name, len, "oversized message from the language server skipped");
                self.pos = start + HEADER.len();
                continue;
            }
            while self.unread().len() < len {
                if !self.fill()? {
                    return Ok(false);
                }
            }
            let body = &self.input[self.pos..self.pos + len];
            if !is_message(body) {
                tracing::warn!(server = %self.name, len, "undecodable message from the language server skipped");
                // The length may have been wrong: look for headers inside the body too.
                self.pos = start + HEADER.len();
                continue;
            }
            self.out.clear();
            self.out_pos = 0;
            self.out
                .extend_from_slice(format!("Content-Length: {len}\r\n\r\n").as_bytes());
            self.out.extend_from_slice(body);
            self.pos += len;
            return Ok(true);
        }
    }
}

impl<R: Read> Read for Resync<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.out_pos >= self.out.len() && !self.next_frame()? {
            return Ok(0);
        }
        let n = buf.len().min(self.out.len() - self.out_pos);
        buf[..n].copy_from_slice(&self.out[self.out_pos..self.out_pos + n]);
        self.out_pos += n;
        Ok(n)
    }
}

/// The offset of the first `Content-Length:` (any case) in `bytes`.
fn find_header(bytes: &[u8]) -> Option<usize> {
    bytes
        .windows(HEADER.len())
        .position(|w| w.eq_ignore_ascii_case(HEADER))
}

/// `(end of the header block, start of the body)` for the first empty line.
fn find_blank_line(bytes: &[u8]) -> Option<(usize, usize)> {
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            let rest = &bytes[i + 1..];
            if rest.starts_with(b"\r\n") {
                return Some((i + 1, i + 3));
            }
            if rest.starts_with(b"\n") {
                return Some((i + 1, i + 2));
            }
            // A lone `\r` and nothing more yet: wait for the byte after it.
            if rest == b"\r" || rest.is_empty() {
                return None;
            }
        }
        i += 1;
    }
    None
}

/// The `Content-Length` of a header block of `Name: value` lines.
fn parse_header_block(block: &[u8]) -> Option<usize> {
    let text = std::str::from_utf8(block).ok()?;
    let mut lines = text.lines();
    let first = lines.next()?;
    let digits = first.get(HEADER.len()..)?.trim();
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // The other header lines (`Content-Type`) must at least look like headers.
    if !lines.all(|l| l.contains(':')) {
        return None;
    }
    // Overflow is a "huge" length, which the cap then rejects.
    Some(digits.parse().unwrap_or(usize::MAX))
}

/// Whether `body` is a JSON-RPC message `async-lsp` decodes: `jsonrpc: "2.0"` and a
/// request, notification or response. Only the fields that decide it are looked at; the
/// payload (`params`, `result`) is skipped without building a tree of it.
fn is_message(body: &[u8]) -> bool {
    use serde::{Deserialize, Deserializer};
    use serde_json::value::RawValue;
    use std::borrow::Cow;

    /// A field kept as its raw text; unlike `Option`, `null` is a value.
    fn raw<'de, D: Deserializer<'de>>(d: D) -> Result<Option<&'de RawValue>, D::Error> {
        <&RawValue>::deserialize(d).map(Some)
    }

    #[derive(Deserialize)]
    struct Probe<'a> {
        #[serde(borrow)]
        jsonrpc: Option<Cow<'a, str>>,
        #[serde(borrow, default, deserialize_with = "raw")]
        id: Option<&'a RawValue>,
        #[serde(borrow, default, deserialize_with = "raw")]
        method: Option<&'a RawValue>,
        // Read only so that a malformed `error` rejects the message.
        #[allow(dead_code)]
        error: Option<ErrorProbe<'a>>,
    }

    #[derive(Deserialize)]
    struct ErrorProbe<'a> {
        // `i32`, as lsp-types has them.
        #[allow(dead_code)]
        code: i32,
        // Borrowed unless it holds escapes (quotes, newlines and paths are common in real
        // messages), which a `&str` cannot be.
        #[serde(borrow)]
        #[allow(dead_code)]
        message: Cow<'a, str>,
    }

    // A derived struct also reads from a JSON array (`["2.0",1,"m",null]`); a message is an
    // object.
    if body.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return false;
    }
    let Ok(m) = serde_json::from_slice::<Probe>(body) else {
        return false;
    };
    if m.jsonrpc.as_deref() != Some("2.0") {
        return false;
    }
    // An `i32` or a string (lsp-types' `NumberOrString`).
    let id_ok =
        |v: &RawValue| v.get().starts_with('"') || serde_json::from_str::<i32>(v.get()).is_ok();
    if let Some(method) = m.method {
        return method.get().starts_with('"') && m.id.is_none_or(id_ok);
    }
    m.id.is_some_and(id_ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(body: &str) -> Vec<u8> {
        format!("Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
    }

    fn read_all(input: Vec<u8>, limit: usize) -> Vec<u8> {
        let mut out = Vec::new();
        Resync::with_limit(std::io::Cursor::new(input), "t", limit)
            .read_to_end(&mut out)
            .unwrap();
        out
    }

    const A: &str = r#"{"jsonrpc":"2.0","method":"a"}"#;
    const B: &str = r#"{"jsonrpc":"2.0","method":"b"}"#;

    /// Hands out at most `sizes[n % len]` bytes per read.
    struct Dribble<R> {
        inner: R,
        sizes: Vec<usize>,
        n: usize,
    }

    impl<R: Read> Read for Dribble<R> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let max = self.sizes[self.n % self.sizes.len()];
            self.n += 1;
            let n = buf.len().min(max);
            self.inner.read(&mut buf[..n])
        }
    }

    fn read_dribbled(input: Vec<u8>, sizes: &[usize]) -> Vec<u8> {
        let inner = Dribble {
            inner: std::io::Cursor::new(input),
            sizes: sizes.to_vec(),
            n: 0,
        };
        let mut out = Vec::new();
        Resync::new(inner, "t").read_to_end(&mut out).unwrap();
        out
    }

    fn big(n: usize) -> String {
        format!(
            r#"{{"jsonrpc":"2.0","method":"big","params":"{}"}}"#,
            "x".repeat(n)
        )
    }

    #[test]
    fn a_rewind_after_a_big_frame_survives_the_buffer_compaction() {
        // A frame over 16 KiB is consumed, the next header is already buffered, its body
        // arrives in pieces (the buffer is compacted meanwhile) and is not a message: the
        // scan resumes inside it and still finds the frame after.
        let junk_body = format!(r#"{{"not":"rpc","pad":"{}"}}"#, "y".repeat(6000));
        let input = [frame(&big(20_000)), frame(&junk_body), frame(B)].concat();
        for sizes in [&[4000][..], &[5000][..], &[3000, 7000][..], &[1, 2, 3][..]] {
            assert_eq!(
                read_dribbled(input.clone(), sizes),
                [frame(&big(20_000)), frame(B)].concat(),
                "reads of {sizes:?}"
            );
        }
    }

    #[test]
    fn only_what_async_lsp_decodes_counts_as_a_message() {
        let ok = |b: &str| is_message(b.as_bytes());
        assert!(ok(r#"{"jsonrpc":"2.0","method":"m","params":{"a":[1,2]}}"#));
        assert!(ok(r#"{"jsonrpc":"2.0","id":7,"method":"m"}"#));
        assert!(ok(r#"{"jsonrpc":"2.0","id":"x","result":null}"#));
        assert!(ok(
            r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32601,"message":"no"}}"#
        ));
        // An id lsp-types cannot hold, a non-string method, a bad error, no id on a reply.
        assert!(!ok(r#"{"jsonrpc":"2.0","id":1.5,"result":1}"#));
        assert!(!ok(r#"{"jsonrpc":"2.0","id":4294967296,"result":1}"#));
        assert!(!ok(r#"{"jsonrpc":"2.0","method":5}"#));
        assert!(!ok(
            r#"{"jsonrpc":"2.0","id":1,"error":{"code":4294967296,"message":"x"}}"#
        ));
        assert!(!ok(r#"{"jsonrpc":"2.0","result":1}"#));
        assert!(!ok(r#"{"jsonrpc":"2.0","id":null,"result":1}"#));
        assert!(!ok(r#"[]"#));
        // A struct also reads from an array; a message must be an object.
        assert!(!ok(r#"["2.0",1,"m",null]"#));
        assert!(!ok(r#"  ["2.0",1,"m",null]"#));
        assert!(ok("  \n{\"jsonrpc\":\"2.0\",\"method\":\"m\"}"));
    }

    #[test]
    fn frames_split_across_tiny_reads_come_out_whole() {
        let input = [frame(A), frame(&big(20_000)), frame(B)].concat();
        assert_eq!(read_dribbled(input.clone(), &[1, 2, 3]), input);
    }

    #[test]
    fn a_header_and_junk_split_across_reads_are_found() {
        let mut input = b"banner Content-Len\nsecond line\r\n".to_vec();
        input.extend(frame(A));
        input.extend(b"xx");
        input.extend(frame(B));
        for sizes in [&[1][..], &[2][..], &[7][..], &[1, 3][..]] {
            assert_eq!(
                read_dribbled(input.clone(), sizes),
                [frame(A), frame(B)].concat(),
                "reads of {sizes:?}"
            );
        }
    }

    #[test]
    fn lf_only_headers_are_accepted() {
        let input = format!("Content-Length: {}\n\n{A}", A.len()).into_bytes();
        for sizes in [&[1000][..], &[1][..]] {
            assert_eq!(read_dribbled(input.clone(), sizes), frame(A));
        }
    }

    #[test]
    fn the_stream_ending_mid_header_or_mid_body_ends_cleanly() {
        let whole = frame(A);
        for cut in [3, 10, 16, 18, whole.len() - 1] {
            for sizes in [&[1000][..], &[1][..]] {
                assert_eq!(
                    read_dribbled(whole[..cut].to_vec(), sizes),
                    Vec::<u8>::new(),
                    "cut at {cut}"
                );
            }
        }
        // A good frame, then a cut one.
        let input = [frame(A), whole[..whole.len() - 2].to_vec()].concat();
        assert_eq!(read_dribbled(input, &[5]), frame(A));
    }

    #[test]
    fn an_error_reply_with_json_escapes_is_a_message() {
        // Servers put quotes, newlines and Windows paths in their error messages.
        let body = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 3,
            "error": {"code": -32603, "message": "bad \"x\"\nC:\\dir\\f.rs \u{e9}\u{1F600}"},
        })
        .to_string();
        assert!(body.contains("\\n"), "the message really is escaped");
        assert!(is_message(body.as_bytes()));
        assert_eq!(read_dribbled(frame(&body), &[7]), frame(&body));
    }

    /// Endless junk with a good frame at the end, made as it is read.
    struct Junk {
        left: usize,
        tail: Vec<u8>,
    }

    impl Read for Junk {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.left == 0 {
                let n = buf.len().min(self.tail.len());
                buf[..n].copy_from_slice(&self.tail[..n]);
                self.tail.drain(..n);
                return Ok(n);
            }
            let n = buf.len().min(self.left).min(1000);
            for (i, b) in buf[..n].iter_mut().enumerate() {
                *b = if i % 80 == 79 { b'\n' } else { b'j' };
            }
            self.left -= n;
            Ok(n)
        }
    }

    #[test]
    fn a_long_run_of_junk_does_not_pile_up_in_the_buffer() {
        let mut r = Resync::new(
            Junk {
                left: 64 * 1024 * 1024,
                tail: frame(A),
            },
            "t",
        );
        let mut buf = [0u8; 4096];
        let n = r.read(&mut buf).unwrap();
        assert_eq!(&buf[..n], &frame(A)[..n]);
        assert!(
            r.input.capacity() < 256 * 1024,
            "the buffer grew to {}",
            r.input.capacity()
        );
    }

    #[test]
    fn a_run_of_bad_frames_does_not_pile_up_in_the_buffer() {
        // Each bad frame is a complete header and body that is not a message.
        let bad = frame(r#"{"not":"rpc"}"#);
        let mut input = Vec::new();
        while input.len() < 8 * 1024 * 1024 {
            input.extend(&bad);
        }
        input.extend(frame(A));
        let mut r = Resync::new(std::io::Cursor::new(input), "t");
        let mut out = Vec::<u8>::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = r.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            out.extend(&buf[..n]);
        }
        assert_eq!(out, frame(A));
        assert!(
            r.input.capacity() < 256 * 1024,
            "the buffer grew to {}",
            r.input.capacity()
        );
    }

    #[test]
    fn the_buffers_of_a_big_frame_are_released() {
        let input = [frame(&big(3 * 1024 * 1024)), frame(A), frame(B)].concat();
        let mut r = Resync::new(std::io::Cursor::new(input), "t");
        let mut buf = vec![0u8; 64 * 1024];
        let mut seen = 0;
        // The big frame, whole.
        while seen < frame(&big(3 * 1024 * 1024)).len() {
            seen += r.read(&mut buf).unwrap();
        }
        assert!(r.input.capacity() > PEAK && r.out.capacity() > PEAK);
        // The next frames: the peak is let go.
        let n = r.read(&mut buf).unwrap();
        assert_eq!(&buf[..n], &frame(A)[..]);
        assert!(r.out.capacity() <= PEAK, "out kept {}", r.out.capacity());
        assert!(
            r.input.capacity() <= PEAK,
            "input kept {}",
            r.input.capacity()
        );
    }

    #[test]
    fn good_frames_pass_through_unchanged() {
        let input = [frame(A), frame(B)].concat();
        assert_eq!(read_all(input.clone(), MAX_BODY), input);
    }

    #[test]
    fn a_length_that_swallows_the_next_message_resyncs_inside_the_body() {
        let mut bad = format!("Content-Length: {}\r\n\r\n{A}", A.len() + 10).into_bytes();
        bad.extend(frame(B));
        assert_eq!(read_all(bad, MAX_BODY), frame(B));
    }

    #[test]
    fn lowercase_headers_and_a_content_type_line_are_accepted() {
        let input = format!(
            "content-length: {}\r\nContent-Type: application/vscode-jsonrpc; charset=utf-8\r\n\r\n{A}",
            A.len()
        );
        assert_eq!(read_all(input.into_bytes(), MAX_BODY), frame(A));
    }

    #[test]
    fn bodies_over_the_cap_are_dropped() {
        let input = [frame(A), frame(B)].concat();
        assert_eq!(read_all(input, A.len() - 1), Vec::<u8>::new());
    }
}
