//! A file's history for the Timeline: the git extension's `logFile` (`extensions/git/dist/main.js`,
//! `Repository.logFile` at offset 538000 and the log parser `pv` at 530800) and `getEmptyTree`.
use crate::{Repository, ScmError, git::GIT_TIMEOUT};
use std::{ffi::OsString, path::Path};

/// `--format=%H%n%aN%n%aE%n%at%n%ct%n%P%n%D%n%B` (`mv`).
const FORMAT: &str = "--format=%H%n%aN%n%aE%n%at%n%ct%n%P%n%D%n%B";

/// A commit's line totals (`git log --shortstat`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShortStat {
    pub files: u32,
    pub insertions: u32,
    pub deletions: u32,
}

/// One commit of a file's log (the extension's `Commit`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEntry {
    pub hash: String,
    pub author_name: String,
    pub author_email: String,
    /// Seconds since the epoch.
    pub author_date: i64,
    pub commit_date: i64,
    pub parents: Vec<String>,
    /// `%D`: the refs pointing at the commit, as git prints them.
    pub refs: String,
    /// The whole message (`%B`) without its last newline.
    pub message: String,
    pub short_stat: Option<ShortStat>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogFileOptions {
    pub max_entries: Option<usize>,
    /// Start the log at this commit (a Timeline page's cursor).
    pub hash: Option<String>,
    pub follow: bool,
    pub short_stats: bool,
}

/// The arguments of `logFile` for `path`.
pub fn log_file_args(path: &Path, o: &LogFileOptions) -> Vec<OsString> {
    let mut args: Vec<OsString> = ["-c", "i18n.logOutputEncoding=UTF-8", "log", FORMAT, "-z"]
        .map(Into::into)
        .into();
    // `t?.maxEntries&&...`: zero is no limit, as in the extension.
    if let Some(n) = o.max_entries.filter(|n| *n > 0) {
        args.push(format!("-n{n}").into());
    }
    if let Some(hash) = &o.hash {
        args.push(hash.into());
    }
    if o.short_stats {
        args.push("--shortstat".into());
    }
    if o.follow {
        args.push("--follow".into());
    }
    args.push("--".into());
    args.push(path.as_os_str().to_owned());
    args
}

/// The arguments of `getCommit` (`git show -s --decorate=full --shortstat`, as the extension
/// runs it): one commit read by its hash alone, with its line totals. No pathspec: the totals
/// are the whole commit's, and a commit from before a rename resolves. `show` (not `log -n1`)
/// prints the totals of a merge commit too.
pub fn commit_args(hash: &str) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "-c",
        "i18n.logOutputEncoding=UTF-8",
        "show",
        "-s",
        "--decorate=full",
        "--shortstat",
        FORMAT,
        "-z",
    ]
    .map(Into::into)
    .into();
    args.push(hash.into());
    // Whatever the hash says, it is a revision here and never a path.
    args.push("--".into());
    args
}

fn is_hash(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `N files changed, M insertions(+), K deletions(-)` (`eR`): a line that does not say so is
/// zeros, as in the extension.
fn parse_short_stat(line: &str) -> ShortStat {
    let mut stat = ShortStat::default();
    let words: Vec<&str> = line.split([',', ' ']).filter(|w| !w.is_empty()).collect();
    if !line.contains("changed") {
        return stat;
    }
    for pair in words.windows(2) {
        let Ok(n) = pair[0].parse::<u32>() else {
            continue;
        };
        if pair[1].starts_with("file") {
            stat.files = n;
        } else if pair[1].starts_with("insertion") {
            stat.insertions = n;
        } else if pair[1].starts_with("deletion") {
            stat.deletions = n;
        }
    }
    stat
}

/// The records of `git log -z` with the format above: NUL ends each record's message, and
/// `--shortstat` puts its line (`\n 1 file changed, ...\n`) between that NUL and the next
/// record. A record that is cut short or malformed is skipped; nothing panics.
pub fn parse_log(stdout: &[u8]) -> Vec<LogEntry> {
    let text = String::from_utf8_lossy(stdout);
    let mut entries: Vec<LogEntry> = Vec::new();
    let mut rest: &str = &text;
    // The first record starts with its hash; every later one follows a NUL and maybe a stat.
    loop {
        let trimmed = rest.trim_start_matches('\n');
        if trimmed.is_empty() {
            break;
        }
        // A stat line before the next hash belongs to the record before it.
        let first_line = trimmed.split('\n').next().unwrap_or("");
        if !is_hash(first_line) {
            if first_line.contains("changed")
                && let Some(last) = entries.last_mut()
                && last.short_stat.is_none()
            {
                last.short_stat = Some(parse_short_stat(first_line));
            }
            rest = trimmed.split_once('\n').map_or("", |(_, r)| r);
            continue;
        }
        let Some((record, after)) = trimmed.split_once('\0') else {
            // No NUL: the output was cut; what is left is not a whole record.
            break;
        };
        rest = after;
        let mut lines = record.splitn(8, '\n');
        let (Some(hash), Some(name), Some(email), Some(at), Some(ct), Some(parents), Some(refs)) = (
            lines.next(),
            lines.next(),
            lines.next(),
            lines.next(),
            lines.next(),
            lines.next(),
            lines.next(),
        ) else {
            continue;
        };
        let message = lines.next().unwrap_or("");
        let message = message.strip_suffix('\n').unwrap_or(message);
        entries.push(LogEntry {
            hash: hash.to_string(),
            author_name: name.to_string(),
            author_email: email.to_string(),
            author_date: at.parse().unwrap_or(0),
            commit_date: ct.parse().unwrap_or(0),
            parents: parents.split_whitespace().map(str::to_string).collect(),
            refs: refs.to_string(),
            message: message.to_string(),
            short_stat: None,
        });
    }
    entries
}

impl Repository {
    /// `logFile`: the commits that touched `path`, newest first. A repository with no commit
    /// yet has no history.
    pub fn log_file(&self, path: &Path, o: &LogFileOptions) -> Result<Vec<LogEntry>, ScmError> {
        match self.run(&log_file_args(path, o), None, GIT_TIMEOUT) {
            Ok(out) => Ok(parse_log(&out)),
            Err(ScmError::Git { stderr, .. })
                if stderr.contains("does not have any commits yet") =>
            {
                Ok(Vec::new())
            }
            Err(e) => Err(e),
        }
    }

    /// `getCommit`: the commit `hash` with its message and line totals; `None` when git does not
    /// know it.
    pub fn commit_by_hash(&self, hash: &str) -> Result<Option<LogEntry>, ScmError> {
        let out = self.run(&commit_args(hash), None, GIT_TIMEOUT)?;
        Ok(parse_log(&out).into_iter().find(|e| e.hash == hash))
    }

    /// `getEmptyTree`: the hash of the empty tree, the "parent" of a first commit.
    pub fn empty_tree(&self) -> Result<String, ScmError> {
        let out = self.git(&["hash-object", "-t", "tree", "/dev/null"])?;
        Ok(String::from_utf8_lossy(&out).trim().to_string())
    }

    /// What `commit` is compared with: its first parent, or the empty tree for a root commit
    /// (`getEmptyTree`, as the bundle's `git.viewCommit` does).
    pub fn first_parent_or_empty(&self, commit: &str) -> Result<String, ScmError> {
        match self.git(&["rev-parse", "--verify", "--quiet", &format!("{commit}^")]) {
            Ok(out) if !out.is_empty() => Ok(String::from_utf8_lossy(&out).trim().to_string()),
            _ => self.empty_tree(),
        }
    }

    /// `git show --textconv <rev>:<path>`: the file in a commit or tree; `None` when it is not
    /// there (a file the commit added, or deleted).
    pub fn show_at(&self, rev: &str, path: &Path) -> Result<Option<Vec<u8>>, ScmError> {
        let Some(rel) = self.relative(path) else {
            return Ok(None);
        };
        let mut spec = OsString::from(format!("{rev}:"));
        spec.push(rel.as_os_str());
        match self.git(&[OsString::from("show"), OsString::from("--textconv"), spec]) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(ScmError::Git { stderr, .. })
                if stderr.contains("does not exist")
                    || stderr.contains("exists on disk, but not in")
                    || stderr.contains("invalid object name")
                    || stderr.contains("bad revision") =>
            {
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }
}
