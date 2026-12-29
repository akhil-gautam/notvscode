//! Threads on disk: one JSON Lines file per thread, `<id>.jsonl`, whose first line is a
//! [`Header`] and every other line one [`ThreadEvent`]. Appending an event is one `write` of
//! one line, so a crash loses at most the line being written; a torn or unreadable line is
//! skipped on load.
use crate::model::{Thread, ThreadEvent};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
};

/// The log format version in each header.
pub const FORMAT_VERSION: u32 = 1;

/// `~/Library/Application Support/notvscode/threads`.
pub fn default_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Application Support/notvscode/threads"))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    pub v: u32,
    pub id: String,
    pub cwd: PathBuf,
    pub created_at: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("invalid thread id {0:?}")]
    BadId(String),
    #[error("{path}: {reason}")]
    Corrupt { path: PathBuf, reason: String },
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// What the history list shows for a thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadSummary {
    pub id: String,
    pub title: String,
    pub cwd: PathBuf,
    pub created_at: u64,
    pub updated_at: u64,
    /// The agent that last worked on the thread.
    pub agent_name: Option<String>,
}

/// Thread ids become file names: only ASCII letters, digits, `-` and `_` are accepted.
fn check_id(id: &str) -> Result<(), StoreError> {
    let ok = !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if ok {
        Ok(())
    } else {
        Err(StoreError::BadId(id.to_string()))
    }
}

fn line<T: Serialize>(value: &T) -> Result<Vec<u8>, StoreError> {
    let mut bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    bytes.push(b'\n');
    Ok(bytes)
}

#[derive(Clone, Debug)]
pub struct ThreadStore {
    dir: PathBuf,
}

impl ThreadStore {
    pub fn new(dir: impl Into<PathBuf>) -> ThreadStore {
        ThreadStore { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn path(&self, id: &str) -> Result<PathBuf, StoreError> {
        check_id(id)?;
        Ok(self.dir.join(format!("{id}.jsonl")))
    }

    /// Start the log for `thread` (replacing any old log with its id) with its current state.
    pub fn create(&self, thread: &Thread) -> Result<ThreadLog, StoreError> {
        self.rewrite(thread)?;
        self.open(&thread.id)
    }

    /// Append to the existing log of thread `id`. A line torn by a crash is terminated first,
    /// so it costs only itself.
    pub fn open(&self, id: &str) -> Result<ThreadLog, StoreError> {
        let path = self.path(id)?;
        let torn = fs::read(&path)?.last().is_some_and(|&b| b != b'\n');
        let mut file = OpenOptions::new().append(true).open(&path)?;
        if torn {
            file.write_all(b"\n")?;
        }
        Ok(ThreadLog { file, path })
    }

    /// Replace the log of `thread` with its compact form ([`Thread::events`]), atomically and
    /// durably: the new log is on disk before it replaces the old one, so a power loss leaves
    /// one or the other, never an empty file.
    pub fn rewrite(&self, thread: &Thread) -> Result<(), StoreError> {
        let path = self.path(&thread.id)?;
        fs::create_dir_all(&self.dir)?;
        let mut bytes = line(&Header {
            v: FORMAT_VERSION,
            id: thread.id.clone(),
            cwd: thread.cwd.clone(),
            created_at: thread.created_at,
        })?;
        for event in thread.events() {
            bytes.extend(line(&event)?);
        }
        // Its own temp name per rewrite, so two rewrites never write or rename each other's.
        let tmp = self
            .dir
            .join(format!(".{}.jsonl.{}.tmp", thread.id, uuid::Uuid::new_v4()));
        let write = || -> Result<(), StoreError> {
            let mut file = File::create(&tmp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, &path)?;
            Ok(())
        };
        if let Err(e) = write() {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        // The rename itself is durable once the directory is.
        if let Err(e) = File::open(&self.dir).and_then(|d| d.sync_all()) {
            tracing::debug!("cannot sync {}: {e}", self.dir.display());
        }
        Ok(())
    }

    /// Rebuild thread `id` from its log, skipping lines that do not parse.
    pub fn load(&self, id: &str) -> Result<Thread, StoreError> {
        let path = self.path(id)?;
        let corrupt = |reason: String| StoreError::Corrupt {
            path: path.clone(),
            reason,
        };
        let mut lines = BufReader::new(File::open(&path)?).split(b'\n');
        let header = match lines.next() {
            Some(first) => serde_json::from_slice::<Header>(&first?)
                .map_err(|e| corrupt(format!("bad header: {e}")))?,
            None => return Err(corrupt("empty file".into())),
        };
        if header.id != id {
            return Err(corrupt(format!("header names thread {:?}", header.id)));
        }
        let mut thread = Thread::with_id(header.id, header.cwd, header.created_at);
        let mut skipped = 0usize;
        for bytes in lines {
            let bytes = bytes?;
            if bytes.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            match serde_json::from_slice::<ThreadEvent>(&bytes) {
                Ok(event) => thread.apply(&event),
                Err(_) => skipped += 1,
            }
        }
        if skipped > 0 {
            tracing::warn!(path = %path.display(), skipped, "skipped unreadable thread events");
        }
        Ok(thread)
    }

    /// Every readable thread, most recently updated first. Unreadable logs are skipped.
    pub fn list(&self) -> Vec<ThreadSummary> {
        let Ok(dir) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut out: Vec<ThreadSummary> = dir
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name();
                let id = name.to_str()?.strip_suffix(".jsonl")?;
                match self.load(id) {
                    Ok(t) => Some(ThreadSummary {
                        agent_name: t.current_agent().map(|r| r.agent_name.clone()),
                        id: t.id,
                        title: t.title,
                        cwd: t.cwd,
                        created_at: t.created_at,
                        updated_at: t.updated_at,
                    }),
                    Err(e) => {
                        tracing::warn!("skipping thread {id}: {e}");
                        None
                    }
                }
            })
            .collect();
        out.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        out
    }

    pub fn delete(&self, id: &str) -> Result<(), StoreError> {
        match fs::remove_file(self.path(id)?) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            other => Ok(other?),
        }
    }
}

/// An open thread log that events are appended to as they happen.
#[derive(Debug)]
pub struct ThreadLog {
    file: File,
    path: PathBuf,
}

impl ThreadLog {
    pub fn append(&mut self, event: &ThreadEvent) -> Result<(), StoreError> {
        self.file.write_all(&line(event)?)?;
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}
