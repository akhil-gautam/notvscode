//! What the user attached to the next message: files, folders, an editor selection, problems
//! and images, as VS Code's chat attachment model has them (`chatAttachmentModel`), with its
//! pill texts (`chatAttachmentWidgets`, `chatVariableEntries`). Images are capped when they
//! are attached, one by one and in total, so a large paste never sits in memory waiting to be
//! sent and a prompt never outgrows the JSON-RPC line limit (pre-audit T13-06, T14-03).
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
};

/// At most this many attachments per message (ours).
pub const MAX_ATTACHMENTS: usize = 32;
/// The largest image attached (ours; VS Code refuses image files over 30 MB and downscales
/// the rest, which we do not).
pub const MAX_IMAGE_BYTES: usize = 5 * 1024 * 1024;
/// All of a message's images together (ours). Base64 makes them 4/3 larger: 20 MiB of images
/// is about 27 MiB of prompt, well under `nv_jsonrpc`'s 64 MiB line limit.
pub const MAX_TOTAL_IMAGE_BYTES: usize = 20 * 1024 * 1024;
/// At most this many problem lines attached per `#problems` pill (ours; VS Code caps problems).
pub const MAX_PROBLEMS: usize = 200;
/// At most this many bytes of problem text per `#problems` pill (ours).
pub const MAX_PROBLEM_BYTES: usize = 64 * 1024;

/// nls `chatPasteProviders` `pastedImageName` (1.143.0 16951; 1.141.0 15645).
pub const PASTED_IMAGE: &str = "Pasted Image";

/// A place in a document: its 0-based line, and the byte column within that line (past the
/// line's end: the end of the line).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TextPos {
    pub line: u32,
    pub column: u32,
}

impl TextPos {
    pub fn new(line: u32, column: u32) -> TextPos {
        TextPos { line, column }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Attachment {
    File {
        path: PathBuf,
    },
    Folder {
        path: PathBuf,
    },
    /// The range `start..end` of `path`, shown as lines `start_line..=end_line` (1-based).
    /// Only the range is kept, as VS Code's `attachmentModel.addFile(uri, range)` does: its
    /// text is read bounded at send time, from the open document (unsaved changes included)
    /// or else from disk.
    Selection {
        path: PathBuf,
        start_line: u32,
        end_line: u32,
        start: TextPos,
        end: TextPos,
    },
    /// Problem lines (`12:5 error: message`) of `path`; `None`: every file's.
    Problems {
        path: Option<PathBuf>,
        lines: Vec<String>,
    },
    Image {
        name: String,
        mime: String,
        data: Vec<u8>,
    },
}

/// Cap problem lines to [`MAX_PROBLEMS`] and [`MAX_PROBLEM_BYTES`].
pub fn cap_problems(lines: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    let mut bytes = 0usize;
    for line in lines.into_iter().take(MAX_PROBLEMS) {
        let add = line.len() + 1;
        if bytes + add > MAX_PROBLEM_BYTES {
            break;
        }
        bytes += add;
        out.push(line);
    }
    out
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// VS Code's `${basename} ${dirname}` (the attachment widget's `D`; pre-audit T13-02).
fn name_and_dir(path: &Path) -> String {
    let dir = path
        .parent()
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!("{} {dir}", file_name(path))
}

/// A content id for an image: two pastes of the same picture are one attachment.
fn content_id(data: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    data.hash(&mut h);
    h.finish()
}

impl Attachment {
    /// Whole lines `start_line..=end_line` (1-based) of `path`, without the last one's line
    /// break.
    pub fn lines(path: PathBuf, start_line: u32, end_line: u32) -> Attachment {
        Attachment::Selection {
            path,
            start_line,
            end_line,
            start: TextPos::new(start_line.saturating_sub(1), 0),
            end: TextPos::new(end_line.saturating_sub(1), u32::MAX),
        }
    }

    /// The pill's text: the file name; `a.rs:12-20` for a selection (`a.rs:12` for one
    /// line); `All Problems` / `Problems in a.rs` (`chatVariableEntries` 1.143.0 17435 /
    /// 17436); the image's name.
    pub fn label(&self) -> String {
        match self {
            Attachment::File { path } | Attachment::Folder { path } => file_name(path),
            Attachment::Selection {
                path,
                start_line,
                end_line,
                ..
            } if start_line == end_line => format!("{}:{start_line}", file_name(path)),
            Attachment::Selection {
                path,
                start_line,
                end_line,
                ..
            } => format!("{}:{start_line}-{end_line}", file_name(path)),
            Attachment::Problems { path: None, .. } => "All Problems".into(),
            Attachment::Problems {
                path: Some(path), ..
            } => format!("Problems in {}", file_name(path)),
            Attachment::Image { name, .. } => name.clone(),
        }
    }

    /// The accessible name (`chatAttachmentWidgets`): `chat.fileAttachment` `Attached file,
    /// {0}` (1.143.0 13644), `chat.fileAttachmentWithRange` `Attached file, {0}, line {1} to
    /// line {2}` (13646), `chat.imageAttachment` `Attached image, {0}` (13648). `{0}` is the
    /// file name and its folder (`a.rs /w/src`). Problems have no bundle text: their label.
    pub fn aria(&self) -> String {
        match self {
            Attachment::File { path } | Attachment::Folder { path } => {
                format!("Attached file, {}", name_and_dir(path))
            }
            Attachment::Selection {
                path,
                start_line,
                end_line,
                ..
            } => format!(
                "Attached file, {}, line {start_line} to line {end_line}",
                name_and_dir(path)
            ),
            Attachment::Problems { .. } => self.label(),
            Attachment::Image { name, .. } => format!("Attached image, {name}"),
        }
    }

    /// [`Attachment::aria`] of a pill with a remove button: `chat.attachment.withDeleteHint`
    /// `{0} (Delete)` (1.143.0 13622).
    pub fn aria_with_delete_hint(&self) -> String {
        format!("{} (Delete)", self.aria())
    }

    /// Identity for de-duplication: the kind and path (with the range for a selection); an
    /// image by its content, as VS Code dedupes by the entry's content id (T13-04).
    pub fn key(&self) -> String {
        match self {
            Attachment::File { path } => format!("file:{}", path.display()),
            Attachment::Folder { path } => format!("folder:{}", path.display()),
            Attachment::Selection {
                path, start, end, ..
            } => format!(
                "selection:{}:{}:{}-{}:{}",
                path.display(),
                start.line,
                start.column,
                end.line,
                end.column
            ),
            Attachment::Problems { path, .. } => match path {
                Some(p) => format!("problems:{}", p.display()),
                None => "problems:".into(),
            },
            Attachment::Image { data, .. } => format!("image:{:016x}", content_id(data)),
        }
    }

    /// The file or folder path for file-backed attachments (File, Folder, Selection), matching
    /// VS Code's `$I.toUri` (`workbench.desktop.main.js` 1.143.0 offset 4182203).
    pub fn file_path(&self) -> Option<&Path> {
        match self {
            Attachment::File { path }
            | Attachment::Folder { path }
            | Attachment::Selection { path, .. } => Some(path),
            Attachment::Problems { .. } | Attachment::Image { .. } => None,
        }
    }

    fn image_bytes(&self) -> usize {
        match self {
            Attachment::Image { data, .. } => data.len(),
            _ => 0,
        }
    }
}

/// What [`AttachmentSet::add`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AddResult {
    Added,
    Duplicate,
    /// [`MAX_ATTACHMENTS`] are attached.
    Full,
    /// An image over [`MAX_IMAGE_BYTES`]: the message to show (`chatAttachmentResolveService`
    /// `imageTooLargeMessage`, 1.143.0 13611).
    TooLarge(String),
    /// The message's images would exceed [`MAX_TOTAL_IMAGE_BYTES`]: the message to show
    /// (`chat.imageLimitExceededAttachment`, 1.143.0 13651).
    OverBudget(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AttachmentSet {
    items: Vec<Attachment>,
}

impl AttachmentSet {
    pub fn add(&mut self, a: Attachment) -> AddResult {
        let a = match a {
            Attachment::Problems { path, lines } => Attachment::Problems {
                path,
                lines: cap_problems(lines),
            },
            other => other,
        };
        let key = a.key();
        if self.items.iter().any(|x| x.key() == key) {
            return AddResult::Duplicate;
        }
        if self.items.len() >= MAX_ATTACHMENTS {
            return AddResult::Full;
        }
        let bytes = a.image_bytes();
        if bytes > MAX_IMAGE_BYTES {
            return AddResult::TooLarge(format!(
                "The image {} is too large to be attached.",
                a.label()
            ));
        }
        let total: usize = self.items.iter().map(Attachment::image_bytes).sum();
        if bytes > 0 && total + bytes > MAX_TOTAL_IMAGE_BYTES {
            return AddResult::OverBudget(format!("Image not sent due to limit: {}", a.label()));
        }
        self.items.push(a);
        AddResult::Added
    }

    pub fn remove(&mut self, index: usize) -> Option<Attachment> {
        (index < self.items.len()).then(|| self.items.remove(index))
    }

    /// Retain only attachments for which `keep` returns true. Returns true if any were removed.
    pub fn retain(&mut self, keep: impl FnMut(&Attachment) -> bool) -> bool {
        let before = self.items.len();
        self.items.retain(keep);
        self.items.len() != before
    }

    pub fn take(&mut self) -> Vec<Attachment> {
        std::mem::take(&mut self.items)
    }

    pub fn items(&self) -> &[Attachment] {
        &self.items
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// VS Code's `chatHasFileAttachments`: an attachment of kind `file`, which a file or a
    /// file range is and a folder (`directory`) is not (pre-audit T13-05).
    pub fn has_files(&self) -> bool {
        self.items
            .iter()
            .any(|a| matches!(a, Attachment::File { .. } | Attachment::Selection { .. }))
    }

    /// A pasted image's name: `Pasted Image`, then `Pasted Image 2`, `Pasted Image 3`, … as
    /// VS Code numbers them (`chatPasteProviders`).
    pub fn pasted_image_name(&self) -> String {
        let taken = |name: &str| {
            self.items
                .iter()
                .any(|a| matches!(a, Attachment::Image { name: n, .. } if n == name))
        };
        let mut name = PASTED_IMAGE.to_string();
        let mut n = 2;
        while taken(&name) {
            name = format!("{PASTED_IMAGE} {n}");
            n += 1;
        }
        name
    }
}
