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
    /// Read 1-based inclusive line range `start_line..=end_line`, bounded to `max_bytes`.
    /// Returns `Ok(Some(text))` if it fits and is UTF-8 text, `Ok(None)` if it exceeds
    /// `max_bytes` or is binary / non-UTF-8.
    fn read_lines(
        &self,
        path: &Path,
        start_line: u32,
        end_line: u32,
        max_bytes: usize,
    ) -> io::Result<Option<String>> {
        let bytes = self.read(path)?;
        read_lines_bounded(io::Cursor::new(bytes), start_line, end_line, max_bytes)
    }
}

/// Stream 1-based inclusive lines `start_line..=end_line` from `reader`, stopping as soon as
/// `end_line` ends or the collected slice would exceed `max_bytes`. Never allocates past
/// `max_bytes` even on a multi-hundred-MB single-line file.
fn read_lines_bounded<R: io::BufRead>(
    mut reader: R,
    start_line: u32,
    end_line: u32,
    max_bytes: usize,
) -> io::Result<Option<String>> {
    if start_line == 0 || end_line < start_line {
        return Ok(Some(String::new()));
    }
    let mut out = Vec::new();
    let mut line: u32 = 1;
    while line <= end_line {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            break;
        }
        let nl = buf.iter().position(|&b| b == b'\n');
        let take = nl.map_or(buf.len(), |pos| pos + 1);
        if line >= start_line {
            let chunk = &buf[..take];
            // Allow one extra trailing newline (stripped below) before rejecting on max_bytes.
            if out.len() + chunk.len() > max_bytes.saturating_add(2) {
                return Ok(None);
            }
            out.extend_from_slice(chunk);
        }
        if nl.is_some() {
            line += 1;
        }
        reader.consume(take);
    }
    if out.last() == Some(&b'\n') {
        out.pop();
        if out.last() == Some(&b'\r') {
            out.pop();
        }
    }
    if out.len() > max_bytes || out.iter().take(8192).any(|&b| b == 0) {
        return Ok(None);
    }
    Ok(String::from_utf8(out).ok())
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
    fn read_lines(
        &self,
        path: &Path,
        start_line: u32,
        end_line: u32,
        max_bytes: usize,
    ) -> io::Result<Option<String>> {
        let file = std::fs::File::open(path)?;
        read_lines_bounded(io::BufReader::new(file), start_line, end_line, max_bytes)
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
                let text = match files.read_lines(&real, *start_line, *end_line, limit) {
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
