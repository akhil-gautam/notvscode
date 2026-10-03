//! File IO for the editor: streaming UTF-8 load into a `Rope` with BOM and line-ending
//! detection, atomic save that preserves both, and directory watching ([`watch`]). No UI
//! dependencies.
//!
//! v1 loads synchronously (callers run it on a background executor). `LoadState` and the
//! progress callback are the shape the streaming large-file UX builds on in a later plan.
pub mod watch;

/// `path` without `.` components or doubled and trailing separators, and with each `..` resolved
/// against the component before it (lexically: no symlink is followed). A `..` at the root stays
/// there; a relative path keeps the `..` it cannot resolve. The one normaliser the trust
/// decisions use (the store, the language-server hub and the documents' names), so a path cannot
/// name one folder and be judged as another.
pub fn clean_path(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => match out.components().next_back() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                Some(Component::RootDir | Component::Prefix(_)) => {}
                _ => out.push(".."),
            },
            other => out.push(other),
        }
    }
    out
}

use nv_text::{LineEnding, Rope, RopeBuilder};
use std::{
    fs,
    io::{self, BufWriter, Read, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

/// Bytes read per `read` call while streaming a file into the rope.
pub const CHUNK_SIZE: usize = 64 * 1024;
/// Files larger than this open with syntax highlighting disabled (spec §2 `fs`).
pub const SYNTAX_SIZE_LIMIT: u64 = 100 * 1024 * 1024;

const BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    /// Not valid UTF-8. Decoded lossily (U+FFFD) and opened read-only in v1.
    Unknown,
}

impl Encoding {
    /// VS Code's status bar label.
    pub fn label(self) -> &'static str {
        match self {
            Encoding::Utf8 => "UTF-8",
            Encoding::Utf8Bom => "UTF-8 with BOM",
            Encoding::Unknown => "Unknown",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileMeta {
    pub encoding: Encoding,
    pub line_ending: LineEnding,
    /// True when saving would lose data (non-UTF-8 input).
    pub read_only: bool,
    /// True for files above [`SYNTAX_SIZE_LIMIT`].
    pub syntax_disabled: bool,
    pub len_bytes: u64,
    /// True when the file mixed line endings and was normalized to `line_ending` on load
    /// (the next save writes the normalized text).
    pub eol_normalized: bool,
}

impl FileMeta {
    /// Metadata for a new, unsaved UTF-8 buffer.
    pub fn new_utf8(line_ending: LineEnding) -> Self {
        Self {
            encoding: Encoding::Utf8,
            line_ending,
            read_only: false,
            syntax_disabled: false,
            len_bytes: 0,
            eol_normalized: false,
        }
    }
}

/// Progress of a load, reported through the callback of [`load_with_progress`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadState {
    Loading { bytes_done: u64, bytes_total: u64 },
    Loaded,
    Failed(String),
}

/// What a file looked like on disk (VS Code's `etag`: modification time and size). A document
/// remembers the stamp of what it last read or wrote; a different one means the file changed
/// behind its back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiskStamp {
    pub mtime: Option<SystemTime>,
    pub len: u64,
}

/// The stamp of the file at `path` (through symlinks); `None` when it is not there.
pub fn stamp(path: &Path) -> Option<DiskStamp> {
    let m = fs::metadata(path).ok()?;
    Some(DiskStamp {
        mtime: m.modified().ok(),
        len: m.len(),
    })
}

#[derive(Debug, thiserror::Error)]
pub enum FsError {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("{0}: not saved, the file is not valid UTF-8 and is open read-only")]
    ReadOnly(PathBuf),
    /// The file changed on disk since it was read or last written (`FILE_MODIFIED_SINCE`).
    #[error("{0}: the content of the file is newer")]
    Stale(PathBuf),
    /// The caller gave the write up (the file was renamed meanwhile) before it replaced the
    /// file: nothing was written.
    #[error("{0}: not saved, the file was renamed")]
    Abandoned(PathBuf),
}

impl FsError {
    fn io(path: &Path, source: io::Error) -> Self {
        FsError::Io {
            path: path.to_path_buf(),
            source,
        }
    }
}

#[derive(Debug)]
pub struct Loaded {
    pub rope: Rope,
    pub meta: FileMeta,
    /// The file's stamp taken just before it was read: a change during the read shows as a
    /// newer file afterwards, never as an older one.
    pub stamp: Option<DiskStamp>,
}

pub fn load(path: &Path) -> Result<Loaded, FsError> {
    load_with_progress(path, &mut |_| {})
}

pub fn load_with_progress(
    path: &Path,
    progress: &mut dyn FnMut(LoadState),
) -> Result<Loaded, FsError> {
    let before = stamp(path);
    let result = (|| {
        // VS Code's disk provider (`DiskFileSystemProvider.openFileForRead`) refuses what is
        // not a regular file, with its own wording (nls `fileIsDirectory`,
        // `fileNotRegular`):
        //   if(r.isDirectory())throw qn(f(3238,null),"EntryIsADirectory");
        //   if(!r.isFile())throw qn(f(3242,null),"Unavailable")
        // 3238 "File is a directory", 3242 "File is not a regular file". It opens with
        // O_NONBLOCK first; this checks before opening, since opening a FIFO blocks until
        // something writes to it and the load would never end.
        let kind = fs::metadata(path)?.file_type();
        if kind.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::IsADirectory,
                "File is a directory",
            ));
        }
        if !kind.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "File is not a regular file",
            ));
        }
        let file = fs::File::open(path)?;
        let total = file.metadata()?.len();
        let (rope, encoding) = decode_reader(file, total, progress)?;
        Ok::<_, io::Error>((rope, encoding, total))
    })();
    match result {
        Ok((rope, encoding, total)) => {
            progress(LoadState::Loaded);
            let (rope, line_ending, eol_normalized) = normalize_line_endings(rope);
            Ok(Loaded {
                rope,
                meta: FileMeta {
                    encoding,
                    line_ending,
                    read_only: encoding == Encoding::Unknown,
                    syntax_disabled: total > SYNTAX_SIZE_LIMIT,
                    len_bytes: total,
                    eol_normalized,
                },
                stamp: before,
            })
        }
        Err(err) => {
            progress(LoadState::Failed(err.to_string()));
            Err(FsError::io(path, err))
        }
    }
}

/// Line-break counts of a text: `\r\n` pairs, lone `\r`, lone `\n`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EolCounts {
    pub crlf: usize,
    pub cr: usize,
    pub lf: usize,
}

impl EolCounts {
    pub fn of(rope: &Rope) -> Self {
        let mut counts = EolCounts::default();
        let mut after_cr = false;
        for chunk in rope.byte_chunks(0..rope.len_bytes()) {
            for &b in chunk {
                match b {
                    b'\n' if after_cr => {
                        counts.cr -= 1;
                        counts.crlf += 1;
                    }
                    b'\n' => counts.lf += 1,
                    b'\r' => counts.cr += 1,
                    _ => {}
                }
                after_cr = b == b'\r';
            }
        }
        counts
    }

    /// VS Code's choice (`PieceTreeTextBufferFactory._getEOL`): CRLF when `\r\n` plus lone
    /// `\r` make up more than half of all breaks, otherwise LF (also for no breaks at all).
    /// Lone `\r` is never kept as the file's line ending.
    pub fn dominant(self) -> LineEnding {
        let total = self.crlf + self.cr + self.lf;
        if total > 0 && (self.cr + self.crlf) * 2 > total {
            LineEnding::CrLf
        } else {
            LineEnding::Lf
        }
    }
}

/// Rewrites every line break to the dominant ending (see [`EolCounts::dominant`]), like VS
/// Code does when it opens a file. Returns the text, its ending, and whether anything changed.
/// A file that already uses one ending is returned as is (an O(1) move).
pub fn normalize_line_endings(rope: Rope) -> (Rope, LineEnding, bool) {
    let counts = EolCounts::of(&rope);
    let eol = counts.dominant();
    let mixed = match eol {
        LineEnding::CrLf => counts.cr + counts.lf > 0,
        _ => counts.cr + counts.crlf > 0,
    };
    if !mixed {
        return (rope, eol, false);
    }
    let mut builder = RopeBuilder::new();
    let mut line = String::new();
    let mut after_cr = false;
    for text in rope.chunks_in(0..rope.len_bytes()) {
        for c in text.chars() {
            match c {
                '\n' if after_cr => {}
                '\n' | '\r' => {
                    line.push_str(eol.as_str());
                    builder.append(&line);
                    line.clear();
                }
                c => line.push(c),
            }
            after_cr = c == '\r';
        }
    }
    builder.append(&line);
    (builder.finish(), eol, true)
}

/// Streams `reader` into a rope in [`CHUNK_SIZE`] reads. Strips a UTF-8 BOM, keeps UTF-8
/// sequences that straddle reads intact, and replaces invalid bytes with U+FFFD (reported as
/// [`Encoding::Unknown`]). `total` is only used for progress reports.
pub fn decode_reader<R: Read>(
    mut reader: R,
    total: u64,
    progress: &mut dyn FnMut(LoadState),
) -> io::Result<(Rope, Encoding)> {
    let mut builder = RopeBuilder::new();
    let mut buf = vec![0u8; CHUNK_SIZE];
    let mut pending: Vec<u8> = Vec::with_capacity(CHUNK_SIZE + 4);
    let mut bom: Option<bool> = None;
    let mut lossy = false;
    let mut done: u64 = 0;
    loop {
        let n = match reader.read(&mut buf) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        let eof = n == 0;
        pending.extend_from_slice(&buf[..n]);
        done += n as u64;
        if bom.is_none() && (pending.len() >= BOM.len() || eof) {
            let has = pending.starts_with(&BOM);
            if has {
                pending.drain(..BOM.len());
            }
            bom = Some(has);
        }
        if bom.is_some() {
            let consumed = decode_prefix(&pending, eof, &mut builder, &mut lossy);
            pending.drain(..consumed);
        }
        if eof {
            break;
        }
        progress(LoadState::Loading {
            bytes_done: done,
            bytes_total: total.max(done),
        });
    }
    let encoding = match (lossy, bom == Some(true)) {
        (true, _) => Encoding::Unknown,
        (false, true) => Encoding::Utf8Bom,
        (false, false) => Encoding::Utf8,
    };
    Ok((builder.finish(), encoding))
}

/// Appends the decodable prefix of `bytes` to `builder`; returns how many bytes it consumed.
/// An incomplete sequence at the end is left for the next read unless `eof`.
fn decode_prefix(bytes: &[u8], eof: bool, builder: &mut RopeBuilder, lossy: &mut bool) -> usize {
    let mut pos = 0;
    while pos < bytes.len() {
        match std::str::from_utf8(&bytes[pos..]) {
            Ok(s) => {
                builder.append(s);
                return bytes.len();
            }
            Err(e) => {
                let valid = e.valid_up_to();
                // The first `valid_up_to` bytes are valid UTF-8 by definition.
                builder.append(std::str::from_utf8(&bytes[pos..pos + valid]).unwrap_or(""));
                pos += valid;
                match e.error_len() {
                    Some(bad) => {
                        *lossy = true;
                        builder.append("\u{FFFD}");
                        pos += bad;
                    }
                    None if eof => {
                        *lossy = true;
                        builder.append("\u{FFFD}");
                        return bytes.len();
                    }
                    None => return pos,
                }
            }
        }
    }
    pos
}

/// Writes `rope` to `path` atomically: a temp file in the same directory, fsync, rename, then
/// fsync of the directory. Writes a BOM for [`Encoding::Utf8Bom`], keeps the original file's
/// permissions (a new file gets `0666 & !umask`), and writes through a symlink to its target.
/// Line endings are whatever the rope holds. When the directory refuses the temp file but the
/// file itself is writable, the file is overwritten in place instead (VS Code's default write).
/// A file this user may not write (`access(2)`) is refused, as writing it in place would be:
/// the directory alone would let the rename replace it.
pub fn save(path: &Path, rope: &Rope, meta: &FileMeta) -> Result<(), FsError> {
    save_checked(path, rope, meta, None).map(|_| ())
}

/// [`save`] that first checks the file is still as `expected` says (its stamp when the caller
/// read or wrote it): a different stamp is [`FsError::Stale`] and nothing is written. A file
/// that is gone is written again; `None` writes whatever is there. Returns the stamp of the
/// file written.
pub fn save_checked(
    path: &Path,
    rope: &Rope,
    meta: &FileMeta,
    expected: Option<DiskStamp>,
) -> Result<Option<DiskStamp>, FsError> {
    save_checked_unless(path, rope, meta, expected, &|| false)
}

/// [`save_checked`] that asks `abandon` right before it replaces the file: `true` drops the
/// temp file and writes nothing ([`FsError::Abandoned`]), so a file renamed while the temp
/// file was written is not put back at its old path.
pub fn save_checked_unless(
    path: &Path,
    rope: &Rope,
    meta: &FileMeta,
    expected: Option<DiskStamp>,
    abandon: &dyn Fn() -> bool,
) -> Result<Option<DiskStamp>, FsError> {
    if meta.read_only {
        return Err(FsError::ReadOnly(path.to_path_buf()));
    }
    replace(
        path,
        |file| write_contents(file, rope, meta),
        expected,
        abandon,
    )
}

/// Writes `bytes` to `path` the way [`save`] writes a document: atomically, keeping the
/// file's permissions and symlink, falling back to an in-place write only when the directory
/// refuses a temp file. For files that are not open in an editor (an agent's write, undoing
/// one). A file this process may not write is refused, as the file system would refuse
/// writing it in place: replacing it would get round its permissions.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), FsError> {
    replace(
        path,
        |file| {
            file.write_all(bytes)?;
            file.flush()
        },
        None,
        &|| false,
    )
    .map(|_| ())
}

/// Whether this process may write the existing file `path` (`access(2)`: its owner, group
/// and mode against this process's user). True when there is no such file.
fn may_write(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return true;
    };
    // SAFETY: `c` is a NUL-terminated string that outlives the call; access only reads it.
    let denied = unsafe { libc::access(c.as_ptr(), libc::W_OK) } != 0;
    !(denied && io::Error::last_os_error().kind() == io::ErrorKind::PermissionDenied)
}

/// Replaces `path`'s contents with what `write` puts in a file; see [`save`]. A file this
/// process may not write is refused ([`io::ErrorKind::PermissionDenied`]); a stamp that is not
/// `expected` is [`FsError::Stale`]; `abandon` is asked right before the rename.
fn replace(
    path: &Path,
    write: impl Fn(&mut fs::File) -> io::Result<()>,
    expected: Option<DiskStamp>,
    abandon: &dyn Fn() -> bool,
) -> Result<Option<DiskStamp>, FsError> {
    // The directory would let a rename replace a file its owner may not write, which writing
    // it in place would not.
    if fs::metadata(path).is_ok_and(|m| m.permissions().readonly()) || !may_write(path) {
        return Err(FsError::io(
            path,
            io::Error::from(io::ErrorKind::PermissionDenied),
        ));
    }
    if let Some(expected) = expected
        && let Some(now) = stamp(path)
        && now != expected
    {
        return Err(FsError::Stale(path.to_path_buf()));
    }
    let target = match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => {
            fs::canonicalize(path).map_err(|e| FsError::io(path, e))?
        }
        _ => path.to_path_buf(),
    };
    let dir = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let io = |e| FsError::io(&target, e);
    let existing = fs::metadata(&target).ok();
    let mut tmp = match temp_file_in(dir, existing.is_none()) {
        Ok(tmp) => tmp,
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied && existing.is_some() => {
            // The directory refuses a temp file but the file is writable: write it in
            // place, unless it is no longer the file this save started from.
            let written =
                write_in_place(&target, &write, existing.as_ref(), abandon).map_err(io)?;
            if !written {
                return Err(FsError::Abandoned(path.to_path_buf()));
            }
            return Ok(stamp(&target));
        }
        Err(e) => return Err(io(e)),
    };
    write(tmp.as_file_mut()).map_err(io)?;
    tmp.as_file().sync_all().map_err(io)?;
    if let Some(existing) = &existing {
        fs::set_permissions(tmp.path(), existing.permissions()).map_err(io)?;
    }
    // Gave up, or the path no longer names the file this save started from (renamed away,
    // replaced by another): replacing it would put the old path back or overwrite a
    // stranger.
    if abandon()
        || existing
            .as_ref()
            .is_some_and(|e| !fs::metadata(&target).is_ok_and(|now| same_file(e, &now)))
    {
        return Err(FsError::Abandoned(path.to_path_buf()));
    }
    tmp.persist(&target)
        .map_err(|e| FsError::io(&target, e.error))?;
    // Makes the rename durable. The data is already on disk, so a filesystem that refuses to
    // sync a directory does not fail the save.
    if let Ok(d) = fs::File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(stamp(&target))
}

/// A temp file in `dir`. For a new file it is created with mode 0666, which the OS narrows by
/// the umask, so the saved file gets the same mode as any other new file.
fn temp_file_in(dir: &Path, new_file: bool) -> io::Result<tempfile::NamedTempFile> {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    if new_file {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o666));
    }
    #[cfg(not(unix))]
    let _ = new_file;
    builder.tempfile_in(dir)
}

/// Whether two metadata name the same file (device and inode).
fn same_file(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        a.dev() == b.dev() && a.ino() == b.ino()
    }
    #[cfg(not(unix))]
    {
        let _ = (a, b);
        true
    }
}

/// Write `target` where it is. `Ok(false)` and nothing touched if `abandon` says so or the
/// file opened is not the one `started_from`: the file is only truncated once it is known
/// to be the right one.
fn write_in_place(
    target: &Path,
    write: impl Fn(&mut fs::File) -> io::Result<()>,
    started_from: Option<&fs::Metadata>,
    abandon: &dyn Fn() -> bool,
) -> io::Result<bool> {
    let mut file = fs::OpenOptions::new().write(true).open(target)?;
    let same = match started_from {
        Some(e) => same_file(e, &file.metadata()?),
        None => true,
    };
    if abandon() || !same {
        return Ok(false);
    }
    file.set_len(0)?;
    write(&mut file)?;
    file.sync_all()?;
    Ok(true)
}

fn write_contents(file: &mut fs::File, rope: &Rope, meta: &FileMeta) -> io::Result<()> {
    let mut w = BufWriter::new(file);
    if meta.encoding == Encoding::Utf8Bom {
        w.write_all(&BOM)?;
    }
    rope.write_to(&mut w)?;
    w.flush()
}
