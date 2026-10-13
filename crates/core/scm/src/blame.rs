//! `git blame` of a file at a commit (the Git extension's `blame2` and `Bk`): which commit
//! last changed each line, and the texts the status bar item and the editor annotation show.
use crate::{Repository, ScmError};
use std::{ops::Range, path::Path};

/// `subject` is cut to this many characters (plus an ellipsis) in a template.
const SUBJECT_LIMIT: usize = 50;

/// One commit's part in a file: who and when, and the lines it last changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlameHunk {
    pub hash: String,
    pub author_name: String,
    pub author_email: String,
    /// Seconds since the epoch.
    pub author_time: i64,
    pub summary: String,
    /// Rows of the file (0-based, end exclusive), in the order git reported them; a commit
    /// that changed several places has several.
    pub ranges: Vec<Range<u32>>,
}

/// The hunks of `git blame --incremental` output; commits that come up again are merged into
/// their first hunk. A truncated or garbled output gives what could be read of it and never
/// panics.
pub fn parse_incremental(stdout: &str) -> Vec<BlameHunk> {
    let mut hunks: Vec<BlameHunk> = Vec::new();
    let mut index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    // The block being read: hash, final line, last line, then the fields of a first sight.
    let mut hash: Option<String> = None;
    let mut rows: Option<(u32, u32)> = None;
    let (mut name, mut email, mut time, mut summary) = (None, None, None, None);
    for line in stdout.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if hash.is_none() {
            let head = line.as_bytes().get(..40);
            if head.is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit)) {
                let mut parts = line.split(' ');
                let (h, _original, final_line, count) =
                    (parts.next(), parts.next(), parts.next(), parts.next());
                let n = |s: Option<&str>| s.and_then(|s| s.parse::<u32>().ok());
                if let (Some(h), Some(first), Some(count)) = (h, n(final_line), n(count)) {
                    hash = Some(h.to_string());
                    // Final line numbers are 1-based; rows are 0-based.
                    let start = first.saturating_sub(1);
                    rows = Some((start, start.saturating_add(count)));
                }
            }
            continue;
        }
        if let Some(v) = line.strip_prefix("author ") {
            name = Some(v.to_string());
        } else if let Some(v) = line.strip_prefix("author-mail ") {
            email = Some(v.trim_start_matches('<').trim_end_matches('>').to_string());
        } else if let Some(v) = line.strip_prefix("author-time ") {
            time = v.trim().parse::<i64>().ok();
        } else if let Some(v) = line.strip_prefix("summary ") {
            summary = Some(v.to_string());
        } else if line.starts_with("filename ")
            && let (Some(h), Some((start, end))) = (hash.take(), rows.take())
        {
            let range = start..end;
            match index.get(&h) {
                Some(&i) => hunks[i].ranges.push(range),
                None => {
                    index.insert(h.clone(), hunks.len());
                    hunks.push(BlameHunk {
                        hash: h,
                        author_name: name.take().unwrap_or_default(),
                        author_email: email.take().unwrap_or_default(),
                        author_time: time.take().unwrap_or_default(),
                        summary: summary.take().unwrap_or_default(),
                        ranges: vec![range],
                    });
                }
            }
            (name, email, time, summary) = (None, None, None, None);
        }
    }
    hunks
}

/// Lookup of a row's hunk by bisection: built once per blame result.
#[derive(Clone, Debug, Default)]
pub struct BlameIndex {
    /// (start, end, hunk) sorted by start; the ranges of one file never overlap.
    rows: Vec<(u32, u32, u32)>,
}

impl BlameIndex {
    pub fn new(hunks: &[BlameHunk]) -> BlameIndex {
        let mut rows: Vec<(u32, u32, u32)> = hunks
            .iter()
            .enumerate()
            .flat_map(|(i, h)| h.ranges.iter().map(move |r| (r.start, r.end, i as u32)))
            .collect();
        rows.sort_unstable();
        BlameIndex { rows }
    }

    /// The index in the hunk list that last changed `row`.
    pub fn hunk_at(&self, row: u32) -> Option<usize> {
        let i = self.rows.partition_point(|(start, _, _)| *start <= row);
        let (start, end, hunk) = *self.rows.get(i.checked_sub(1)?)?;
        (start <= row && row < end).then_some(hunk as usize)
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

/// `git.blame.*.template`: `${hash}`, `${hashShort}`, `${subject}` (cut to 50 characters),
/// `${authorName}`, `${authorEmail}`, `${authorDate}` and `${authorDateAgo}`; anything else
/// stays as written. `now` is seconds since the epoch.
pub fn format_template(template: &str, h: &BlameHunk, short_len: usize, now: i64) -> String {
    let mut out = String::with_capacity(template.len() + 32);
    let mut rest = template;
    while let Some(at) = rest.find("${") {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let Some(close) = tail.find('}') else {
            rest = tail;
            break;
        };
        match &tail[2..close] {
            "hash" => out.push_str(&h.hash),
            "hashShort" => out.extend(h.hash.chars().take(short_len)),
            "subject" => out.push_str(&subject(&h.summary)),
            "authorName" => out.push_str(&h.author_name),
            "authorEmail" => out.push_str(&h.author_email),
            "authorDate" => out.push_str(&locale_string(h.author_time)),
            "authorDateAgo" => out.push_str(&crate::from_now(h.author_time, now)),
            _ => out.push_str(&tail[..=close]),
        }
        rest = &tail[close + 1..];
    }
    out.push_str(rest);
    out
}

/// The subject cut at 50 UTF-16 units, as the bundle's `substr` counts them (a character that
/// would straddle the cut is left out whole).
fn subject(summary: &str) -> String {
    if summary.encode_utf16().count() <= SUBJECT_LIMIT {
        return summary.to_string();
    }
    let mut units = 0;
    let cut: String = summary
        .chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= SUBJECT_LIMIT
        })
        .collect();
    format!("{cut}…")
}

/// JavaScript's `toLocaleString()` in an en-US locale: `10/13/2026, 4:05:09 PM`, local time.
fn locale_string(seconds: i64) -> String {
    use chrono::{Datelike, Local, TimeZone, Timelike};
    let Some(t) = Local.timestamp_opt(seconds, 0).single() else {
        return String::new();
    };
    let (pm, hour) = t.hour12();
    format!(
        "{}/{}/{}, {}:{:02}:{:02} {}",
        t.month(),
        t.day(),
        t.year(),
        hour,
        t.minute(),
        t.second(),
        if pm { "PM" } else { "AM" }
    )
}

impl Repository {
    /// `git blame --root --incremental [-w] [rev] -- path` (the Git extension's `blame2`):
    /// the file's hunks as of `rev` (the working tree's HEAD when `None`). `None` when git
    /// cannot blame it (untracked, not in `rev`).
    pub fn blame(
        &self,
        path: &Path,
        rev: Option<&str>,
        ignore_whitespace: bool,
    ) -> Result<Option<Vec<BlameHunk>>, ScmError> {
        let Some(rel) = self.relative(path) else {
            return Ok(None);
        };
        let mut args: Vec<std::ffi::OsString> = ["-c", "i18n.logOutputEncoding=UTF-8", "blame"]
            .iter()
            .map(Into::into)
            .collect();
        args.extend(["--root", "--incremental"].map(Into::into));
        if ignore_whitespace {
            args.push("-w".into());
        }
        if let Some(rev) = rev {
            args.push(rev.into());
        }
        args.push("--".into());
        args.push(rel.into_os_string());
        match self.git(&args) {
            Ok(out) => Ok(Some(parse_incremental(
                String::from_utf8_lossy(&out).trim(),
            ))),
            Err(ScmError::Git { .. }) => Ok(None),
            Err(e) => Err(e),
        }
    }
}
