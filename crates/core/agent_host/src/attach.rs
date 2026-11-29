//! A message's attachments as ACP content blocks, after its text: files embedded as text
//! resources when the agent takes them (else linked), folders linked, selections embedded or
//! fenced, problems as text, images as base64 when the agent takes images. Nothing outside the
//! workspace is ever read, a large file is linked without being read, and the embedded text
//! and the images share budgets, so a prompt stays far below the JSON-RPC line limit.
use base64::Engine as _;
use nv_acp::{
    AgentInfo,
    schema::v1::{
        ContentBlock, EmbeddedResource, EmbeddedResourceResource, ImageContent, ResourceLink,
        TextResourceContents,
    },
    text_block,
};
pub use nv_chat::attachment::TextPos;
use nv_chat::attachment::{
    Attachment, MAX_IMAGE_BYTES, MAX_PROBLEM_BYTES, MAX_PROBLEMS, MAX_TOTAL_IMAGE_BYTES,
};
use std::{
    io,
    path::{Path, PathBuf},
};

/// A file larger than this goes as a link (ours).
pub const MAX_FILE_BYTES: u64 = 256 * 1024;
/// Embedded text over all of a message's attachments (ours).
pub const MAX_TOTAL_BYTES: u64 = 1024 * 1024;
/// A message whose blocks would serialize larger than this is refused (ours): the agent's
/// JSON-RPC peer drops a line over 64 MiB without a word, and the turn would never end.
pub const MAX_PROMPT_BYTES: usize = 48 * 1024 * 1024;

/// What the agent takes (`initialize`'s `promptCapabilities`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Caps {
    pub image: bool,
    pub embedded_context: bool,
}

impl Caps {
    pub fn of(info: Option<&AgentInfo>) -> Caps {
        info.map(|i| Caps {
            image: i.prompt_image,
            embedded_context: i.prompt_embedded_context,
        })
        .unwrap_or_default()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prepared {
    pub blocks: Vec<ContentBlock>,
    /// What was not sent, or sent differently, and why.
    pub notices: Vec<String>,
    /// Every attachment's pill text, in order, for the transcript.
    pub labels: Vec<String>,
}

/// How [`prepare`] reaches the disk: tests count and fake it.
pub trait Files {
    /// The file's size.
    fn len(&self, path: &Path) -> io::Result<u64>;
    /// The file's bytes; called only for a file [`Files::len`] put within the limits.
    fn read(&self, path: &Path) -> io::Result<Vec<u8>>;
    /// The text of `start..end` of `path`, bounded to `max_bytes`: `Ok(None)` when it is
    /// longer, or is not text.
    fn read_range(
        &self,
        path: &Path,
        start: TextPos,
        end: TextPos,
        max_bytes: usize,
    ) -> io::Result<Option<String>> {
        let bytes = self.read(path)?;
        read_range_bounded(io::Cursor::new(bytes), start, end, max_bytes)
    }
}

/// Stream `start..end` from `reader`, with the editor's lines (a line break is `\n`, `\r\n`
/// or a lone `\r`; a column past a line's end is its end). It stops at `end`, or as soon as
/// the text would exceed `max_bytes` (`Ok(None)`), so neither a huge file nor a huge single
/// line is ever held. Not text (a NUL, not UTF-8): `Ok(None)`.
fn read_range_bounded<R: io::BufRead>(
    mut reader: R,
    start: TextPos,
    end: TextPos,
    max_bytes: usize,
) -> io::Result<Option<String>> {
    let from = (start.line, u64::from(start.column));
    let to = (end.line, u64::from(end.column));
    // A line's break is in when the range goes on past that line.
    let break_in = |line: u32| line >= start.line && line < end.line;
    let mut out = Vec::new();
    let (mut line, mut column) = (0u32, 0u64);
    // The last byte was a `\r`: a `\n` now ends that same line.
    let mut after_cr = false;
    'read: loop {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            break;
        }
        let mut used = 0;
        while used < buf.len() {
            let b = buf[used];
            if std::mem::take(&mut after_cr) && b == b'\n' {
                if break_in(line - 1) {
                    out.push(b);
                }
                used += 1;
                continue;
            }
            if (line, column) >= to {
                break 'read;
            }
            if line < start.line && b != b'\n' && b != b'\r' {
                // Before the range: on to the next line break.
                used += buf[used..]
                    .iter()
                    .position(|&b| b == b'\n' || b == b'\r')
                    .unwrap_or(buf.len() - used);
                continue;
            }
            if b == b'\n' || b == b'\r' {
                if break_in(line) {
                    out.push(b);
                }
                line += 1;
                column = 0;
                after_cr = b == b'\r';
            } else {
                if (line, column) >= from {
                    out.push(b);
                }
                column += 1;
            }
            used += 1;
            if out.len() > max_bytes {
                return Ok(None);
            }
        }
        reader.consume(used);
    }
    if out.len() > max_bytes || out.iter().take(8192).any(|&b| b == 0) {
        return Ok(None);
    }
    // A column inside a character (the file changed since it was selected) moves to the
    // character's edge.
    let inside = out
        .iter()
        .take(3)
        .take_while(|&&b| b & 0xC0 == 0x80)
        .count();
    out.drain(..inside);
    match String::from_utf8(out) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.utf8_error().error_len().is_none() => {
            let valid = e.utf8_error().valid_up_to();
            let mut bytes = e.into_bytes();
            bytes.truncate(valid);
            Ok(String::from_utf8(bytes).ok())
        }
        Err(_) => Ok(None),
    }
}

/// The real disk.
pub struct Disk;

impl Files for Disk {
    fn len(&self, path: &Path) -> io::Result<u64> {
        std::fs::metadata(path).map(|m| m.len())
    }
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        // No more than the limit, even if the file grew since it was measured.
        use std::io::Read;
        let mut bytes = Vec::new();
        std::fs::File::open(path)?
            .take(MAX_FILE_BYTES + 1)
            .read_to_end(&mut bytes)?;
        Ok(bytes)
    }
    fn read_range(
        &self,
        path: &Path,
        start: TextPos,
        end: TextPos,
        max_bytes: usize,
    ) -> io::Result<Option<String>> {
        let file = std::fs::File::open(path)?;
        read_range_bounded(io::BufReader::new(file), start, end, max_bytes)
    }
}

/// The selections of a message sent while its agent starts, read when the user sent it
/// (through `files`: the open documents first), for [`prepare`] once the agent says what it
/// takes; everything else is read then. At most [`MAX_TOTAL_BYTES`] of text is kept.
#[derive(Debug, Default)]
pub struct Snapshot {
    /// Each selection's canonical path and range, and its text (`None`: over its limit, or
    /// not text).
    selections: Vec<(PathBuf, TextPos, TextPos, Option<String>)>,
}

impl Snapshot {
    /// Read the selections of `attachments` that lie in `roots` (a read error is left to
    /// [`prepare`], which reads again and says it).
    pub fn take(attachments: &[Attachment], roots: &[PathBuf], files: &dyn Files) -> Snapshot {
        let mut left = MAX_TOTAL_BYTES;
        let mut selections = Vec::new();
        for a in attachments {
            let Attachment::Selection {
                path, start, end, ..
            } = a
            else {
                continue;
            };
            let Ok(real) = inside(path, roots) else {
                continue;
            };
            let limit = MAX_FILE_BYTES.min(left) as usize;
            let text = match limit {
                0 => None,
                _ => match files.read_range(&real, *start, *end, limit) {
                    Ok(text) => text,
                    Err(_) => continue,
                },
            };
            left -= text.as_ref().map_or(0, |t| t.len() as u64);
            selections.push((real, *start, *end, text));
        }
        Snapshot { selections }
    }
}

impl Files for Snapshot {
    fn len(&self, path: &Path) -> io::Result<u64> {
        Disk.len(path)
    }
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        Disk.read(path)
    }
    fn read_range(
        &self,
        path: &Path,
        start: TextPos,
        end: TextPos,
        max_bytes: usize,
    ) -> io::Result<Option<String>> {
        match self
            .selections
            .iter()
            .find(|(p, s, e, _)| p == path && *s == start && *e == end)
        {
            Some((.., text)) => Ok(text.clone().filter(|t| t.len() <= max_bytes)),
            None => Disk.read_range(path, start, end, max_bytes),
        }
    }
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// `file://` and the path, percent-encoded (RFC 3986: unreserved characters and `/` stay).
pub fn file_uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for b in path.to_string_lossy().as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                out.push(*b as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

fn mime_of(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("rs") => "text/x-rust",
        Some("md") | Some("markdown") => "text/markdown",
        Some("json") => "application/json",
        _ => "text/plain",
    }
}

/// `path`'s canonical form when it lies under one of `roots` (canonical); else the notice. A
/// symlink in the workspace whose target is outside is outside; a path that cannot be
/// resolved (gone, no permission) is not read either.
fn inside(path: &Path, roots: &[PathBuf]) -> Result<PathBuf, String> {
    let real = path
        .canonicalize()
        .map_err(|e| format!("Could not read {}: {e}", name_of(path)))?;
    if roots
        .iter()
        .filter_map(|r| r.canonicalize().ok())
        .any(|r| real.starts_with(&r))
    {
        Ok(real)
    } else {
        Err(format!(
            "{} is outside the workspace and was not attached.",
            name_of(path)
        ))
    }
}

fn text_resource(text: String, uri: String, mime: Option<&str>) -> ContentBlock {
    ContentBlock::Resource(EmbeddedResource::new(
        EmbeddedResourceResource::TextResourceContents(
            TextResourceContents::new(text, uri).mime_type(mime.map(str::to_string)),
        ),
    ))
}

/// The blocks for `attachments` (they follow the message's text), what was dropped, and the
/// labels. `roots` are the folders the agent may see: a path outside them is never read.
pub fn prepare(
    attachments: &[Attachment],
    caps: Caps,
    agent_name: &str,
    roots: &[PathBuf],
    files: &dyn Files,
) -> Prepared {
    let mut out = Prepared {
        labels: attachments.iter().map(Attachment::label).collect(),
        ..Prepared::default()
    };
    let mut embedded: u64 = 0;
    let mut images: usize = 0;
    for a in attachments {
        match a {
            Attachment::File { path } => {
                let real = match inside(path, roots) {
                    Ok(real) => real,
                    Err(notice) => {
                        out.notices.push(notice);
                        continue;
                    }
                };
                let name = name_of(&real);
                let uri = file_uri(&real);
                let size = match files.len(&real) {
                    Ok(n) => n,
                    Err(e) => {
                        out.notices.push(format!("Could not read {name}: {e}"));
                        continue;
                    }
                };
                let link = |size: u64| {
                    ContentBlock::ResourceLink(
                        ResourceLink::new(name.clone(), uri.clone()).size(i64::try_from(size).ok()),
                    )
                };
                let fits = size <= MAX_FILE_BYTES && embedded + size <= MAX_TOTAL_BYTES;
                if !caps.embedded_context {
                    out.blocks.push(link(size));
                    continue;
                }
                if !fits {
                    out.notices.push(format!(
                        "{name} is large ({} KB); the agent gets a link instead.",
                        size / 1024
                    ));
                    out.blocks.push(link(size));
                    continue;
                }
                let bytes = match files.read(&real) {
                    Ok(b) => b,
                    Err(e) => {
                        out.notices.push(format!("Could not read {name}: {e}"));
                        continue;
                    }
                };
                let binary = bytes.iter().take(8192).any(|b| *b == 0);
                match String::from_utf8(bytes) {
                    Ok(text) if !binary && text.len() as u64 <= MAX_FILE_BYTES => {
                        embedded += text.len() as u64;
                        out.blocks
                            .push(text_resource(text, uri, Some(mime_of(&real))));
                    }
                    _ => out.blocks.push(link(size)),
                }
            }
            Attachment::Folder { path } => {
                let real = match inside(path, roots) {
                    Ok(real) => real,
                    Err(notice) => {
                        out.notices.push(notice);
                        continue;
                    }
                };
                let mut uri = file_uri(&real);
                if !uri.ends_with('/') {
                    uri.push('/');
                }
                out.blocks
                    .push(ContentBlock::ResourceLink(ResourceLink::new(
                        name_of(&real),
                        uri,
                    )));
            }
            Attachment::Selection {
                path,
                start_line,
                end_line,
                start,
                end,
            } => {
                let real = match inside(path, roots) {
                    Ok(real) => real,
                    Err(notice) => {
                        out.notices.push(notice);
                        continue;
                    }
                };
                let name = name_of(&real);
                let uri = format!("{}#L{start_line}-{end_line}", file_uri(&real));
                let link = || {
                    ContentBlock::ResourceLink(ResourceLink::new(
                        format!("{name}:{start_line}-{end_line}"),
                        uri.clone(),
                    ))
                };
                let remaining = MAX_TOTAL_BYTES.saturating_sub(embedded);
                let limit = MAX_FILE_BYTES.min(remaining) as usize;
                if limit == 0 {
                    out.notices.push(format!(
                        "{name}:{start_line}-{end_line} is large; the agent gets a link instead."
                    ));
                    out.blocks.push(link());
                    continue;
                }
                let text = match files.read_range(&real, *start, *end, limit) {
                    Ok(Some(text)) => text,
                    Ok(None) => {
                        out.notices.push(format!(
                            "{name}:{start_line}-{end_line} is large; the agent gets a link instead."
                        ));
                        out.blocks.push(link());
                        continue;
                    }
                    Err(e) => {
                        out.notices.push(format!("Could not read {name}: {e}"));
                        continue;
                    }
                };
                embedded += text.len() as u64;
                if caps.embedded_context {
                    out.blocks
                        .push(text_resource(text, uri, Some(mime_of(&real))));
                } else {
                    let fence = if text.contains("```") { "````" } else { "```" };
                    out.blocks.push(text_block(format!(
                        "`{}:{start_line}-{end_line}`\n{fence}\n{text}\n{fence}",
                        real.display()
                    )));
                }
            }
            Attachment::Problems { path, lines } => {
                let head = match path {
                    Some(p) => format!("Problems in {}:", p.display()),
                    None => "Problems:".to_string(),
                };
                let remaining = MAX_TOTAL_BYTES.saturating_sub(embedded) as usize;
                let cap_bytes = MAX_PROBLEM_BYTES.min(remaining);
                let mut text = head;
                let mut included = 0usize;
                for l in lines.iter().take(MAX_PROBLEMS) {
                    if text.len() + 1 + l.len() > cap_bytes {
                        break;
                    }
                    text.push('\n');
                    text.push_str(l);
                    included += 1;
                }
                let omitted = lines.len().saturating_sub(included);
                if omitted > 0 {
                    out.notices.push(format!(
                        "{omitted} more problems were omitted due to limit."
                    ));
                }
                embedded += text.len() as u64;
                out.blocks.push(text_block(text));
            }
            Attachment::Image { name, mime, data } => {
                if !caps.image {
                    // `chat.unsupportedImageAttachment` (1.143.0 13669; 1.141.0 12616).
                    out.notices.push(format!(
                        "Image not sent because {agent_name} does not support images: {name}"
                    ));
                    continue;
                }
                if data.len() > MAX_IMAGE_BYTES || images + data.len() > MAX_TOTAL_IMAGE_BYTES {
                    // `chat.imageLimitExceededAttachment` (1.143.0 13651; 1.141.0 12601).
                    out.notices
                        .push(format!("Image not sent due to limit: {name}"));
                    continue;
                }
                images += data.len();
                let b64 = base64::engine::general_purpose::STANDARD.encode(data);
                out.blocks
                    .push(ContentBlock::Image(ImageContent::new(b64, mime.clone())));
            }
        }
    }
    out
}

/// About how large `blocks` are once serialized (their text and data).
pub fn approximate_size(blocks: &[ContentBlock]) -> usize {
    blocks
        .iter()
        .map(|b| match b {
            ContentBlock::Text(t) => t.text.len(),
            ContentBlock::Image(i) => i.data.len(),
            ContentBlock::Resource(r) => match &r.resource {
                EmbeddedResourceResource::TextResourceContents(t) => t.text.len() + t.uri.len(),
                EmbeddedResourceResource::BlobResourceContents(b) => b.blob.len() + b.uri.len(),
                #[allow(unreachable_patterns)]
                _ => 0,
            },
            ContentBlock::ResourceLink(l) => l.uri.len() + l.name.len(),
            #[allow(unreachable_patterns)]
            _ => 256,
        })
        .sum()
}
