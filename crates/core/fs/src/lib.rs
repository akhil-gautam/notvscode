//! File IO for the editor: streaming load into a `Rope` in any of VS Code's encodings
//! ([`encoding`]) with BOM and line-ending detection, atomic save that preserves both, and
//! directory watching ([`watch`]). No UI dependencies.
//!
//! v1 loads synchronously (callers run it on a background executor). `LoadState` and the
//! progress callback are the shape the streaming large-file UX builds on in a later plan.
pub mod encoding;
pub mod stream;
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileMeta {
    /// An id of [`encoding::supported`] (`utf8`, `utf8bom`, `windows1252`, ...). A BOM the file
    /// had is part of the id; saving writes it back.
    pub encoding: &'static str,
    pub line_ending: LineEnding,
    /// True when saving would lose data: some bytes were not valid in `encoding` and became
    /// U+FFFD ([`FileMeta::replacements`]).
    pub read_only: bool,
    /// How many byte sequences were not valid in `encoding` when the file was read.
    pub replacements: usize,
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
            encoding: "utf8",
            line_ending,
            read_only: false,
            replacements: 0,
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
    #[error("{0}: not saved, the file is not valid in its encoding and is open read-only")]
    ReadOnly(PathBuf),
    /// The text has characters the document's encoding cannot represent; nothing was written.
    #[error("{path}: not saved, {source}")]
    Unencodable {
        path: PathBuf,
        #[source]
        source: encoding::EncodeError,
    },
    /// The file changed on disk since it was read or last written (`FILE_MODIFIED_SINCE`).
    #[error("{0}: the content of the file is newer")]
    Stale(PathBuf),
    /// The caller gave the write up (the file was renamed meanwhile) before it replaced the
    /// file: nothing was written.
    #[error("{0}: not saved, the file was renamed")]
    Abandoned(PathBuf),
}

impl FsError {
    /// What went wrong, without the path (the caller names the file itself).
    pub fn reason(&self) -> String {
        match self {
            FsError::Io { source, .. } => source.to_string(),
            FsError::ReadOnly(_) => {
                "not saved, the file is not valid in its encoding and is open read-only".to_string()
            }
            FsError::Unencodable { source, .. } => format!("not saved, {source}"),
            FsError::Stale(_) => "the content of the file is newer".to_string(),
            FsError::Abandoned(_) => "not saved, the file was renamed".to_string(),
        }
    }

    pub(crate) fn io(path: &Path, source: io::Error) -> Self {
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

/// Opens `path` as UTF-8 (a BOM wins), with no guessing.
pub fn load(path: &Path) -> Result<Loaded, FsError> {
    load_with(path, &ReadOptions::default(), &mut |_| {})
}

pub fn load_with_progress(
    path: &Path,
    progress: &mut dyn FnMut(LoadState),
) -> Result<Loaded, FsError> {
    load_with(path, &ReadOptions::default(), progress)
}

/// How a file is decoded.
#[derive(Clone, Copy, Debug)]
pub struct ReadOptions<'a> {
    /// An encoding the caller chose ("Reopen with Encoding"): it wins over a BOM, except that
    /// `utf8` over a UTF-8 BOM is `utf8bom` (bundle `getPreferredReadEncoding`).
    pub explicit: Option<&'a str>,
    /// `files.encoding` for the file.
    pub configured: &'a str,
    /// `files.autoGuessEncoding`.
    pub auto_guess: bool,
    /// `files.candidateGuessEncodings`.
    pub candidates: &'a [String],
}

impl Default for ReadOptions<'_> {
    fn default() -> Self {
        Self {
            explicit: None,
            configured: "utf8",
            auto_guess: false,
            candidates: &[],
        }
    }
}

/// What [`decode_reader`] read.
#[derive(Debug)]
pub struct ReadOutcome {
    pub rope: Rope,
    pub encoding: &'static str,
    /// Byte sequences that were not valid in `encoding` (each became one U+FFFD).
    pub replacements: usize,
}

/// [`load`] with the encoding options and a progress callback.
pub fn load_with(
    path: &Path,
    options: &ReadOptions,
    progress: &mut dyn FnMut(LoadState),
) -> Result<Loaded, FsError> {
    let before = stamp(path);
    let result = (|| {
        let (file, total) = open_regular_file(path)?;
        let read = decode_reader(file, total, options, progress)?;
        Ok::<_, io::Error>((read, total))
    })();
    match result {
        Ok((read, total)) => {
            progress(LoadState::Loaded);
            let encoding = read.encoding;
            let (rope, line_ending, eol_normalized) = normalize_line_endings(read.rope);
            Ok(Loaded {
                rope,
                meta: FileMeta {
                    encoding,
                    line_ending,
                    read_only: read.replacements > 0,
                    replacements: read.replacements,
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

/// VS Code's `DiskFileSystemProvider.openFileForRead` refuses anything that is not a regular
/// file (nls 3238 `fileIsDirectory` "File is a directory", 3242 `fileNotRegular` "File is not
/// a regular file"), checked before opening so a FIFO never blocks the open.
pub(crate) fn open_regular_file(path: &Path) -> io::Result<(fs::File, u64)> {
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
    Ok((file, total))
}

/// [`decode_reader`]'s encoding choice on the bytes read so far: explicit "Reopen with
/// Encoding" (`utf8` over a UTF-8 BOM is `utf8bom`, its BOM skipped), else
/// [`encoding::resolve_for_open_in`] (BOM, NUL pattern, guess, `files.encoding`). Returns the
/// encoding id and the byte length of the BOM to strip.
pub(crate) fn resolve_head_encoding(
    head: &[u8],
    more: bool,
    options: &ReadOptions,
) -> (&'static str, usize) {
    use encoding::{bom_bytes, detect_bom, info, resolve_for_open_in};
    match options.explicit.and_then(info) {
        Some(explicit) => {
            let id = match detect_bom(head) {
                Some(("utf8bom", _)) if explicit.id == "utf8" => "utf8bom",
                _ => explicit.id,
            };
            let own = bom_bytes(if id == "utf8" { "utf8bom" } else { id });
            let len = if !own.is_empty() && head.starts_with(own) {
                own.len()
            } else {
                0
            };
            (id, len)
        }
        None => resolve_for_open_in(
            head,
            more,
            options.configured,
            options.auto_guess,
            options.candidates,
        ),
    }
}

/// Line-break counts of a text: `\r\n` pairs, lone `\r`, lone `\n`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EolCounts {
    pub crlf: usize,
    pub cr: usize,
    pub lf: usize,
}

/// Counts `\r\n`, lone `\r` and lone `\n` in `bytes` on top of `self`; `prev_cr` carries a
/// trailing `\r` of the previous chunk so a `\r\n` split across chunks is one break.
pub(crate) fn count_eol_bytes(bytes: &[u8], prev_cr: &mut bool, counts: &mut EolCounts) {
    let Some(&last) = bytes.last() else { return };
    if *prev_cr && bytes[0] == b'\n' {
        // Counted as a lone `\r` with the chunk before, and as a lone `\n` below.
        counts.cr -= 1;
        counts.crlf += 1;
        counts.lf = counts.lf.wrapping_sub(1);
    }
    let (mut cr, mut crlf) = (0, 0);
    for at in memchr::memchr_iter(b'\r', bytes) {
        match bytes.get(at + 1) {
            Some(b'\n') => crlf += 1,
            _ => cr += 1,
        }
    }
    let breaks = memchr::memchr_iter(b'\n', bytes).count();
    counts.cr += cr;
    counts.crlf += crlf;
    counts.lf = counts.lf.wrapping_add(breaks - crlf);
    *prev_cr = last == b'\r';
}

impl EolCounts {
    pub fn of(rope: &Rope) -> Self {
        let mut counts = EolCounts::default();
        let mut after_cr = false;
        for chunk in rope.byte_chunks(0..rope.len_bytes()) {
            count_eol_bytes(chunk, &mut after_cr, &mut counts);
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
    let mut after_cr = false;
    for text in rope.chunks_in(0..rope.len_bytes()) {
        // The `\n` of a `\r\n` whose `\r` ended the chunk before.
        let rest = if after_cr {
            text.strip_prefix('\n').unwrap_or(text)
        } else {
            text
        };
        let mut counts = EolCounts::default();
        count_eol_bytes(rest.as_bytes(), &mut false, &mut counts);
        builder.append(&normalize_to(rest, counts, eol));
        after_cr = text.ends_with('\r');
    }
    (builder.finish(), eol, true)
}

/// `text`, whose breaks are `counts`, with every one of them turned into `eol` (the same rule
/// as `normalize_line_endings`). A text that has no other break is not copied.
pub(crate) fn normalize_to(
    text: &str,
    counts: EolCounts,
    eol: LineEnding,
) -> std::borrow::Cow<'_, str> {
    let others = match eol {
        LineEnding::Lf => counts.crlf + counts.cr,
        LineEnding::CrLf => counts.cr + counts.lf,
        LineEnding::Cr => counts.crlf + counts.lf,
    };
    if others == 0 {
        return std::borrow::Cow::Borrowed(text);
    }
    let breaks = counts.crlf + counts.cr + counts.lf;
    let mut out = String::with_capacity(text.len() + breaks);
    let bytes = text.as_bytes();
    let mut from = 0;
    for at in memchr::memchr2_iter(b'\r', b'\n', bytes) {
        if at < from {
            // The `\n` of a `\r\n` that is already done.
            continue;
        }
        out.push_str(&text[from..at]);
        out.push_str(eol.as_str());
        from = at + 1 + usize::from(bytes[at] == b'\r' && bytes.get(at + 1) == Some(&b'\n'));
    }
    out.push_str(&text[from..]);
    std::borrow::Cow::Owned(out)
}

/// Streams `reader` into a rope in [`CHUNK_SIZE`] reads. The first [`encoding::GUESS_BYTES`]
/// decide the encoding (BOM, UTF-16 NUL pattern, guess, `files.encoding`; see
/// [`encoding::resolve_for_open`]); the BOM is not part of the text. Sequences that straddle
/// reads stay intact and invalid bytes become U+FFFD (counted in
/// [`ReadOutcome::replacements`]). The text is decoded a chunk at a time, so no second copy of
/// the file is held. `total` is only used for progress reports.
pub fn decode_reader<R: Read>(
    mut reader: R,
    total: u64,
    options: &ReadOptions,
    progress: &mut dyn FnMut(LoadState),
) -> io::Result<ReadOutcome> {
    use encoding::StreamDecoder;
    let mut builder = RopeBuilder::new();
    let mut buf = vec![0u8; CHUNK_SIZE];
    let mut head: Vec<u8> = Vec::with_capacity(CHUNK_SIZE);
    let mut decoder: Option<StreamDecoder> = None;
    let mut chosen = "utf8";
    let mut text = String::new();
    let mut done: u64 = 0;
    loop {
        let n = match reader.read(&mut buf) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        let eof = n == 0;
        done += n as u64;
        let feed: &[u8] = &buf[..n];
        if decoder.is_none() {
            head.extend_from_slice(feed);
            if head.len() < encoding::GUESS_BYTES && !eof {
                progress(LoadState::Loading {
                    bytes_done: done,
                    bytes_total: total.max(done),
                });
                continue;
            }
            // The file goes on past what was read: a character the window cuts is
            // no evidence against UTF-8.
            let more = !eof && (total == 0 || total > head.len() as u64);
            let (id, bom_len) = resolve_head_encoding(&head, more, options);
            chosen = id;
            decoder = StreamDecoder::new(id);
            let d = decoder
                .as_mut()
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "unknown encoding"))?;
            d.decode(&head[bom_len..], eof, &mut text);
            builder.append(&text);
            text.clear();
            head = Vec::new();
        } else if let Some(d) = decoder.as_mut() {
            d.decode(feed, eof, &mut text);
            builder.append(&text);
            text.clear();
        }
        if eof {
            break;
        }
        progress(LoadState::Loading {
            bytes_done: done,
            bytes_total: total.max(done),
        });
    }
    let replacements = decoder.map_or(0, |d| d.replacements());
    Ok(ReadOutcome {
        rope: builder.finish(),
        encoding: chosen,
        replacements,
    })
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
    save_checked_unless(path, rope, meta, expected, false, &|| false)
}

/// [`save_checked`] that asks `abandon` right before it replaces the file: `true` drops the
/// temp file and writes nothing ([`FsError::Abandoned`]), so a file renamed while the temp
/// file was written is not put back at its old path. With `unlock` a read-only file is made
/// writable by its owner first (VS Code's `writeUnlock`, the save error's "Overwrite").
pub fn save_checked_unless(
    path: &Path,
    rope: &Rope,
    meta: &FileMeta,
    expected: Option<DiskStamp>,
    unlock: bool,
    abandon: &dyn Fn() -> bool,
) -> Result<Option<DiskStamp>, FsError> {
    if meta.read_only {
        return Err(FsError::ReadOnly(path.to_path_buf()));
    }
    // Nothing is written when the encoding cannot represent the text, and a refused Overwrite
    // leaves the file's mode as it was: the text is checked before the file is unlocked.
    check_encodable(rope, meta.encoding).map_err(|source| FsError::Unencodable {
        path: path.to_path_buf(),
        source,
    })?;
    if unlock {
        make_writable(path).map_err(|e| FsError::io(path, e))?;
    }
    replace(
        path,
        |file| write_contents(file, rope, meta),
        expected,
        abandon,
    )
}

/// Gives the owner of the file at `path` (through a symbolic link) write permission. A file
/// that is not there is left alone.
fn make_writable(path: &Path) -> io::Result<()> {
    let target = match fs::canonicalize(path) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let mut perms = fs::metadata(&target)?.permissions();
    if !perms.readonly() {
        return Ok(());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        perms.set_mode(perms.mode() | 0o200);
    }
    #[cfg(not(unix))]
    perms.set_readonly(false);
    fs::set_permissions(&target, perms)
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

/// `Ok` when every character of `rope` has a byte in `id` (UTF-8 and UTF-16 hold any text).
pub fn check_encodable(rope: &Rope, id: &str) -> Result<(), encoding::EncodeError> {
    if matches!(id, "utf8" | "utf8bom" | "utf16le" | "utf16be") {
        return Ok(());
    }
    let Some(mut enc) = encoding::StreamEncoder::new(id) else {
        return Ok(());
    };
    let mut sink = Vec::new();
    for chunk in rope.chunks_in(0..rope.len_bytes()) {
        sink.clear();
        enc.encode(chunk, false, &mut sink);
    }
    enc.encode("", true, &mut sink);
    enc.finish()
}

/// `text` as a save of a file in `id` writes it: the BOM the id carries, then the text in the
/// encoding. An index blob staged from an open document is these bytes (the bundle's
/// `repository.stage(uri, text, document.encoding)` encodes the same way). The one encoder
/// path: [`write_contents`] writes through the same [`write_encoded`].
pub fn encode_for_save(text: &str, id: &str) -> io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() + 3);
    write_encoded(&mut out, std::iter::once(text), id)?;
    Ok(out)
}

/// Write `chunks` to `w` as a file in `id`: its BOM, then the text, chunk by chunk. A character
/// the encoding has no byte for is an error after the rest is written.
fn write_encoded<'a>(
    w: &mut impl Write,
    chunks: impl Iterator<Item = &'a str>,
    id: &str,
) -> io::Result<()> {
    w.write_all(encoding::bom_bytes(id))?;
    if matches!(id, "utf8" | "utf8bom") || encoding::info(id).is_none() {
        for chunk in chunks {
            w.write_all(chunk.as_bytes())?;
        }
        return Ok(());
    }
    let Some(mut enc) = encoding::StreamEncoder::new(id) else {
        return Ok(());
    };
    let mut out = Vec::with_capacity(CHUNK_SIZE);
    for chunk in chunks {
        out.clear();
        enc.encode(chunk, false, &mut out);
        w.write_all(&out)?;
    }
    out.clear();
    enc.encode("", true, &mut out);
    w.write_all(&out)?;
    enc.finish()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

fn write_contents(file: &mut fs::File, rope: &Rope, meta: &FileMeta) -> io::Result<()> {
    let mut w = BufWriter::new(file);
    write_encoded(&mut w, rope.chunks_in(0..rope.len_bytes()), meta.encoding)?;
    w.flush()
}
