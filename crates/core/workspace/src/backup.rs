//! Hot exit's backups (VS Code's `WorkingCopyBackupService`): the unsaved text of a dirty
//! document, kept under `<root>/<window backup id>/` so a quit or crash does not lose it.
//!
//! A backup file is one JSON header line, `{"key":..,"meta":..,"len":N}`, then exactly `N`
//! bytes of text. Files are written to a temp name and renamed into place, so a reader sees
//! the old backup or the new one; a file cut short anywhere (a crash mid-write that the rename
//! did not protect, a full disk) fails the length check and reads as absent, so the file on
//! disk wins. Names are hashes of the key: nothing a key contains can leave the root.
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

/// Orders the writes, discards and removals of backups, per file and per folder (the bundle's
/// `ioOperationQueues` and the cancellation token it checks before writing). Every write takes
/// a ticket when it starts; a discard or a removal records the newest ticket at that moment. A
/// write whose ticket is older than what was recorded for its file (or its folder) does not
/// rename into place: an older write never lands after a newer one, nor after the backup was
/// discarded.
///
/// The maps only matter while a write is in flight (an older ticket can only land then): when
/// the last one ends they are emptied, so they never grow with the backups ever written.
#[derive(Default)]
struct Fences {
    next: u64,
    /// Writes between their ticket and their end.
    active: usize,
    files: HashMap<PathBuf, u64>,
    dirs: HashMap<PathBuf, u64>,
}

fn fences() -> &'static Mutex<Fences> {
    static FENCES: OnceLock<Mutex<Fences>> = OnceLock::new();
    FENCES.get_or_init(Mutex::default)
}

/// A write in flight: it holds a ticket until it is dropped.
struct InFlight {
    ticket: u64,
}

impl InFlight {
    fn begin() -> Self {
        let mut f = fences().lock().unwrap_or_else(|e| e.into_inner());
        f.next += 1;
        f.active += 1;
        InFlight { ticket: f.next }
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        let mut f = fences().lock().unwrap_or_else(|e| e.into_inner());
        f.active -= 1;
        if f.active == 0 {
            f.files.clear();
            f.dirs.clear();
        }
    }
}

/// How many paths the ordering remembers. For tests.
#[doc(hidden)]
pub fn ordering_entries_for_test() -> usize {
    let f = fences().lock().unwrap_or_else(|e| e.into_inner());
    f.files.len() + f.dirs.len()
}

/// Records that everything before now is moot for `path` (a file).
fn fence_file(path: &Path) {
    let mut f = fences().lock().unwrap_or_else(|e| e.into_inner());
    f.next += 1;
    let now = f.next;
    if f.active > 0 {
        f.files.insert(path.to_path_buf(), now);
    }
}

/// Records that everything before now is moot for every file in `dir`.
fn fence_dir(dir: &Path) {
    let mut f = fences().lock().unwrap_or_else(|e| e.into_inner());
    f.next += 1;
    let now = f.next;
    if f.active > 0 {
        f.dirs.insert(dir.to_path_buf(), now);
    }
}

/// What a backup is of: a file by its path, or an untitled document by its number.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BackupKey {
    File(PathBuf),
    Untitled(u32),
}

/// What is kept besides the text.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BackupMeta {
    /// The document's resource: the file's path, or `untitled:N`.
    pub resource: String,
    /// The editor's text version when the backup was made.
    pub version_id: u64,
    /// The file's modification time (ms since the epoch) when the document read or wrote it:
    /// a different one on disk later arms the save conflict check.
    pub mtime_ms: Option<i64>,
    pub language: Option<String>,
    pub encoding: Option<String>,
    /// The folder of the window that wrote the backup, when it had one: a folder's backup
    /// folder is named by a hash of it ([`folder_dir`]), and this is how the startup finds
    /// a folder that is gone ([`BackupStore::rehome_gone_folders`]).
    pub folder: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Header {
    key: BackupKey,
    meta: BackupMeta,
    len: u64,
}

/// What [`BackupStore::move_key`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Move {
    /// The backup is in the other folder now, under this key.
    Moved(BackupKey),
    /// The other folder's backup of the key is newer: it stays, and the older one is gone.
    Superseded,
    /// Nothing was moved: the backup stays where it was.
    Stayed,
}

/// The backups of every window, under one root (`<user data>/Backups`).
#[derive(Clone, Debug)]
pub struct BackupStore {
    root: PathBuf,
}

/// A name that cannot hold a path separator or `..`: `[A-Za-z0-9_-]` only.
fn safe_component(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.is_empty() {
        "_".to_string()
    } else {
        clean
    }
}

pub(crate) fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    })
}

/// The folder of the backups of the window that has `folder` open. Like the bundle's
/// `getFolderHash`, it names the folder and not the window: the backups wait for whoever opens
/// that folder next, and no window that closes or is not reopened orphans them. It starts with
/// `folder-`, which a window id (hex digits and dashes) never does.
pub fn folder_dir(folder: &Path) -> String {
    format!("folder-{:016x}", fnv1a(folder.to_string_lossy().as_bytes()))
}

fn file_name(key: &BackupKey) -> String {
    match key {
        BackupKey::File(path) => {
            format!("file-{:016x}", fnv1a(path.to_string_lossy().as_bytes()))
        }
        BackupKey::Untitled(n) => format!("untitled-{n}"),
    }
}

impl BackupStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn dir(&self, window: &str) -> PathBuf {
        self.root.join(safe_component(window))
    }

    fn path(&self, window: &str, key: &BackupKey) -> PathBuf {
        self.dir(window).join(file_name(key))
    }

    /// Stores `content` as the backup of `key`.
    pub fn write(
        &self,
        window: &str,
        key: &BackupKey,
        meta: &BackupMeta,
        content: &str,
    ) -> io::Result<()> {
        self.write_with(window, key, meta, content.len() as u64, |w| {
            w.write_all(content.as_bytes())
        })
    }

    /// Stores `len` bytes that `body` writes (in chunks: the document is never copied whole)
    /// as the backup of `key`. The old backup stays until the new one is complete; when
    /// `body` fails, or writes other than `len` bytes, the temp file goes and the old one
    /// stays.
    pub fn write_with(
        &self,
        window: &str,
        key: &BackupKey,
        meta: &BackupMeta,
        len: u64,
        body: impl FnOnce(&mut dyn Write) -> io::Result<()>,
    ) -> io::Result<()> {
        let dir = self.dir(window);
        fs::create_dir_all(&dir)?;
        let target = self.path(window, key);
        let write = InFlight::begin();
        let started = write.ticket;
        // Unique per write (process and a counter): two writers of one key never share a
        // temp file, so neither can truncate or rename the other's.
        static WRITES: AtomicU64 = AtomicU64::new(0);
        let tmp = dir.join(format!(
            "{}.{}-{}.tmp",
            file_name(key),
            std::process::id(),
            WRITES.fetch_add(1, Ordering::Relaxed)
        ));
        let result = (|| {
            let mut file = io::BufWriter::new(fs::File::create(&tmp)?);
            let header = Header {
                key: key.clone(),
                meta: meta.clone(),
                len,
            };
            let mut line = serde_json::to_vec(&header).map_err(io::Error::other)?;
            line.push(b'\n');
            file.write_all(&line)?;
            let mut counted = Counting {
                inner: &mut file,
                written: 0,
            };
            body(&mut counted)?;
            if counted.written != len {
                return Err(io::Error::other(
                    "the backup body is not the length announced",
                ));
            }
            file.flush()?;
            file.get_ref().sync_all()?;
            Ok(())
        })();
        match result {
            Ok(()) => {
                // The check and the rename are one step under the lock: a discard or a newer
                // write cannot come between them.
                let mut f = fences().lock().unwrap_or_else(|e| e.into_inner());
                let newest = f
                    .files
                    .get(&target)
                    .into_iter()
                    .chain(f.dirs.get(&dir))
                    .copied()
                    .max()
                    .unwrap_or(0);
                if started < newest {
                    // Moot: a newer write or a discard came first.
                    let _ = fs::remove_file(&tmp);
                    return Ok(());
                }
                // Any write that began before this one is moot from here on.
                f.files.insert(target.clone(), started);
                fs::rename(&tmp, &target).inspect_err(|_| {
                    let _ = fs::remove_file(&tmp);
                })
            }
            Err(err) => {
                let _ = fs::remove_file(&tmp);
                Err(err)
            }
        }
    }

    /// The backup of `key`; `None` when there is none or it is not whole.
    pub fn read(&self, window: &str, key: &BackupKey) -> Option<(BackupMeta, String)> {
        let (header, content) = read_file(&self.path(window, key), true)?;
        (header.key == *key).then_some((header.meta, content?))
    }

    /// Takes the backup of `key` away, and the window's folder when it was the last.
    pub fn discard(&self, window: &str, key: &BackupKey) {
        let path = self.path(window, key);
        // Under the lock, so a write that is renaming now lands before the removal and one that
        // started earlier never lands after it.
        let mut f = fences().lock().unwrap_or_else(|e| e.into_inner());
        f.next += 1;
        let now = f.next;
        if f.active > 0 {
            f.files.insert(path.clone(), now);
        }
        let _ = fs::remove_file(&path);
        let _ = fs::remove_dir(self.dir(window));
    }

    /// Moves the backup of `key` from one window's folder to another's. When the other
    /// already holds one for it, the newer of the two (by when it was written) is the one kept
    /// there and the older goes: a relaunch after a crash brings back the newer text, and no
    /// copy is left in a folder no window reads. (VS Code's `moveBackupFolder`, MAIN 492400,
    /// moves the window's folder over the workspace's and keeps the old one as an empty
    /// window's backup; here the folder holds one backup per key.) An untitled backup never
    /// lands on a number that `taken` refuses (an open untitled document's, whose own backup
    /// would be written over it).
    pub fn move_key(
        &self,
        from: &str,
        to: &str,
        key: &BackupKey,
        taken: &dyn Fn(u32) -> bool,
    ) -> Move {
        let (src, dst) = (self.path(from, key), self.path(to, key));
        let written = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
        let Some(src_written) = written(&src) else {
            return Move::Stayed;
        };
        let dst_written = written(&dst);
        match key {
            // A number names a document, not a version of one: the other folder's
            // "Untitled-N", or an open document's, is another text, and this one takes a
            // number neither uses.
            BackupKey::Untitled(n) if dst_written.is_some() || taken(*n) => {
                return match self.renumber_untitled(from, *n, to, taken) {
                    Some(m) => Move::Moved(BackupKey::Untitled(m)),
                    None => Move::Stayed,
                };
            }
            BackupKey::File(_) if dst_written.is_some_and(|d| d > src_written) => {
                self.discard(from, key);
                return Move::Superseded;
            }
            _ => {}
        }
        if fs::create_dir_all(self.dir(to)).is_err() {
            return Move::Stayed;
        }
        // A write that began before the move lands in neither place after it.
        fence_file(&src);
        fence_file(&dst);
        let moved = fs::rename(&src, &dst).is_ok();
        let _ = fs::remove_dir(self.dir(from));
        if moved {
            Move::Moved(key.clone())
        } else {
            Move::Stayed
        }
    }

    /// Moves the backup of untitled document `n` from `from` to `to` under the smallest number
    /// that `to` holds no backup of and `taken` does not refuse; the new number, or `None`
    /// when the backup could not be read or written (it then stays where it was). The copy is
    /// written before the original goes, so a crash in between leaves both.
    pub fn renumber_untitled(
        &self,
        from: &str,
        n: u32,
        to: &str,
        taken: &dyn Fn(u32) -> bool,
    ) -> Option<u32> {
        let key = BackupKey::Untitled(n);
        let (mut meta, content) = self.read(from, &key)?;
        let used = self.list(to);
        let m = (1..)
            .find(|m| !taken(*m) && !used.contains(&BackupKey::Untitled(*m)))
            .expect("a free number");
        let moved = BackupKey::Untitled(m);
        meta.resource = format!("untitled:{m}");
        self.write(to, &moved, &meta, &content).ok()?;
        self.discard(from, &key);
        Some(m)
    }

    /// The keys of the window's whole backups. A file that is not whole is removed (it is
    /// from a write that never finished; the file on disk wins). A temp file is left alone: it
    /// may be a write in progress, and `prune_empty` removes the stale ones at startup.
    pub fn list(&self, window: &str) -> Vec<BackupKey> {
        let Ok(entries) = fs::read_dir(self.dir(window)) else {
            return Vec::new();
        };
        let mut keys = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "tmp") {
                continue;
            }
            match read_file(&path, false) {
                Some((header, _)) if verify(&path, header.len) => keys.push(header.key),
                _ => {
                    let _ = fs::remove_file(&path);
                }
            }
        }
        keys.sort_by_key(|k| format!("{k:?}"));
        keys
    }

    /// Removes every backup of `window` except those of `keep` (backups that were not
    /// brought back: the bundle's `noVeto({except: unrestoredBackups})`).
    pub fn discard_window_except(&self, window: &str, keep: &[BackupKey]) {
        if keep.is_empty() {
            fence_dir(&self.dir(window));
            let _ = fs::remove_dir_all(self.dir(window));
            return;
        }
        for key in self.list(window) {
            if !keep.contains(&key) {
                self.discard(window, &key);
            }
        }
        let _ = fs::remove_dir(self.dir(window));
    }

    /// Startup housekeeping: removes the folders that hold no whole backup (the bundle's
    /// `deleteStaleBackup`). A folder that holds one is never removed here, whether or not
    /// its window opens in this launch: only the user's own answer deletes unsaved text.
    pub fn prune_empty(&self) {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return;
        };
        for entry in entries.flatten() {
            if !entry.path().is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            // Nothing writes yet at startup: a temp file here is from a write that never
            // finished.
            if let Ok(files) = fs::read_dir(entry.path()) {
                for file in files.flatten() {
                    if file.path().extension().is_some_and(|e| e == "tmp") {
                        let _ = fs::remove_file(file.path());
                    }
                }
            }
            if self.list(&name).is_empty() {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }

    /// Startup housekeeping (the bundle's `validateFolders`, MAIN 493494): the backups of a
    /// folder that no longer exists become an empty window's (`convertToEmptyWindowBackup`),
    /// so the unsaved text opens again in an empty window instead of waiting for a path that
    /// is gone. A backup folder whose folder no backup names stays as it is. Returns the new
    /// empty windows' ids.
    pub fn rehome_gone_folders(&self) -> Vec<String> {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut ids = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with("folder-") || !entry.path().is_dir() {
                continue;
            }
            let Some(folder) = self.folder_of(&name) else {
                continue;
            };
            if folder.is_dir() {
                continue;
            }
            let id = crate::session::new_backup_id();
            fence_dir(&entry.path());
            match fs::rename(entry.path(), self.dir(&id)) {
                Ok(()) => ids.push(id),
                Err(err) => {
                    tracing::warn!(%err, folder = %folder.display(), "backups not moved to an empty window");
                }
            }
        }
        ids.sort();
        ids
    }

    /// The folder whose backups the folder `name` holds: the one a whole backup in it names
    /// and whose [`folder_dir`] is `name`.
    fn folder_of(&self, name: &str) -> Option<PathBuf> {
        fs::read_dir(self.dir(name))
            .ok()?
            .flatten()
            .filter(|e| e.path().extension().is_none_or(|x| x != "tmp"))
            .filter_map(|e| read_file(&e.path(), false))
            .filter_map(|(header, _)| header.meta.folder)
            .map(PathBuf::from)
            .find(|folder| folder_dir(folder) == name)
    }

    /// The windows without a folder that have backups (`getEmptyWindowBackups`): each opens
    /// again as an empty window at launch.
    pub fn empty_window_ids(&self) -> Vec<String> {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut ids: Vec<String> = entries
            .flatten()
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| !name.starts_with("folder-") && !self.list(name).is_empty())
            .collect();
        ids.sort();
        ids
    }
}

struct Counting<'a> {
    inner: &'a mut dyn Write,
    written: u64,
}

impl Write for Counting<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.written += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Whether the file at `path` holds exactly `len` bytes after its header line.
fn verify(path: &Path, len: u64) -> bool {
    let Ok(file) = fs::File::open(path) else {
        return false;
    };
    let total = file.metadata().map_or(0, |m| m.len());
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    if reader.read_until(b'\n', &mut line).is_err() || line.last() != Some(&b'\n') {
        return false;
    }
    total == line.len() as u64 + len
}

/// The header of the file at `path`, and (with `body`) its text; `None` unless whole.
fn read_file(path: &Path, body: bool) -> Option<(Header, Option<String>)> {
    let mut reader = BufReader::new(fs::File::open(path).ok()?);
    let mut line = Vec::new();
    reader.read_until(b'\n', &mut line).ok()?;
    if line.pop() != Some(b'\n') {
        return None;
    }
    let header: Header = serde_json::from_slice(&line).ok()?;
    if !body {
        return Some((header, None));
    }
    let mut content = Vec::new();
    reader.read_to_end(&mut content).ok()?;
    if content.len() as u64 != header.len {
        return None;
    }
    Some((header, Some(String::from_utf8(content).ok()?)))
}
