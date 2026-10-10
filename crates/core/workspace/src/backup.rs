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
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
};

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
}

#[derive(Serialize, Deserialize)]
struct Header {
    key: BackupKey,
    meta: BackupMeta,
    len: u64,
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

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    })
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
        let tmp = dir.join(format!("{}.tmp", file_name(key)));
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
            Ok(()) => fs::rename(&tmp, &target).inspect_err(|_| {
                let _ = fs::remove_file(&tmp);
            }),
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
        let _ = fs::remove_file(self.path(window, key));
        let _ = fs::remove_dir(self.dir(window));
    }

    /// The keys of the window's whole backups. A file that is not whole is removed (it is
    /// from a write that never finished; the file on disk wins).
    pub fn list(&self, window: &str) -> Vec<BackupKey> {
        let Ok(entries) = fs::read_dir(self.dir(window)) else {
            return Vec::new();
        };
        let mut keys = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "tmp") {
                let _ = fs::remove_file(&path);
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

    /// Removes every backup of `window`.
    pub fn discard_window(&self, window: &str) {
        let _ = fs::remove_dir_all(self.dir(window));
    }

    /// Removes the folders of every window not in `keep_windows`.
    pub fn prune_unreferenced(&self, keep_windows: &[String]) {
        let keep: Vec<String> = keep_windows.iter().map(|w| safe_component(w)).collect();
        let Ok(entries) = fs::read_dir(&self.root) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !keep.contains(&name) && entry.path().is_dir() {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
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
