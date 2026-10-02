use nv_text::TextEdit;
use std::path::Path;

/// The editor side of an agent session: documents the user has open. Files that are not open
/// are read and written on disk by the session itself.
pub trait HostDelegate {
    /// The text of `path` if it is open in an editor, unsaved changes included.
    fn open_text(&mut self, path: &Path) -> Option<String>;

    /// Apply `edits` (byte ranges into [`HostDelegate::open_text`]) to the open document for
    /// `path` as one undo step, and save it unless it has unsaved changes of the user's.
    fn edit_open(&mut self, path: &Path, edits: &[TextEdit]) -> Result<(), String>;

    /// [`HostDelegate::edit_open`] for the user's own Undo (not the agent's write): a refusal
    /// is worded for the user.
    fn edit_open_for_review(&mut self, path: &Path, edits: &[TextEdit]) -> Result<(), String> {
        self.edit_open(path, edits)
    }

    /// The open document for `path` has changes that are not saved. Its text is the user's
    /// as much as the agent's: a review decision never reads it as the agent's, and never
    /// edits it.
    fn is_dirty(&mut self, _path: &Path) -> bool {
        false
    }
}

/// No editors: every file is read and written on disk.
pub struct NoDocuments;

impl HostDelegate for NoDocuments {
    fn open_text(&mut self, _: &Path) -> Option<String> {
        None
    }
    fn edit_open(&mut self, path: &Path, _: &[TextEdit]) -> Result<(), String> {
        Err(format!("{} is not open", path.display()))
    }
}

/// `new` with the line endings of `existing`: agents write `\n`; a CRLF file stays CRLF.
pub fn match_line_endings(existing: &str, new: &str) -> String {
    let crlf = existing
        .find('\n')
        .is_some_and(|i| existing[..i].ends_with('\r'));
    if crlf && !new.contains("\r\n") {
        new.replace('\n', "\r\n")
    } else {
        new.to_string()
    }
}

/// `fs/read_text_file`'s `line` (1-based) and `limit`, applied to `text`.
pub fn read_lines(text: &str, line: Option<u32>, limit: Option<u32>) -> String {
    if line.is_none() && limit.is_none() {
        return text.to_string();
    }
    let skip = line.map(|l| l.saturating_sub(1) as usize).unwrap_or(0);
    let take = limit.map(|l| l as usize).unwrap_or(usize::MAX);
    text.split_inclusive('\n').skip(skip).take(take).collect()
}
