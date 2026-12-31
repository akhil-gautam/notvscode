//! The commit graph: the log of a repository's branches, what a search leaves of it, and the
//! lanes its lines run in. Laying out is incremental, so a page added at the end moves nothing
//! above it.
use crate::{Repository, ScmError, git::GIT_TIMEOUT};
use std::{collections::HashMap, ffi::OsStr, ops::RangeInclusive, path::PathBuf};

/// NUL ends a record; `0x1f` stands between its fields (`%s` is one line and has neither).
const FORMAT: &str = "--format=%H%x1f%P%x1f%aN%x1f%aE%x1f%at%x1f%ct%x1f%D%x1f%s";

/// What points at a commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LabelKind {
    /// The branch that is checked out.
    Current,
    /// HEAD with no branch.
    DetachedHead,
    Local,
    Remote,
    Tag,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Label {
    pub kind: LabelKind,
    /// `main`, `origin/main`, `v1.0`; `HEAD` when detached.
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphCommit {
    pub hash: String,
    pub parents: Vec<String>,
    pub author: String,
    pub email: String,
    /// Seconds since the epoch.
    pub author_date: i64,
    pub commit_date: i64,
    pub labels: Vec<Label>,
    pub subject: String,
}

/// Which commits the log starts from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    /// Every branch, remote branch and tag, and HEAD.
    #[default]
    All,
    /// What HEAD reaches.
    Head,
    /// What these reach: branches, tags, hashes or ranges.
    Refs(Vec<String>),
}

/// A search typed into one box: `@name` (or `author:`), `file:`, `change:` (a text added or
/// removed), `after:` and `before:`, `#hash`, and any other words, which the message has. Words
/// in double quotes stay together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Search {
    pub words: Vec<String>,
    pub authors: Vec<String>,
    pub files: Vec<String>,
    pub change: Option<String>,
    pub after: Option<String>,
    pub before: Option<String>,
    pub hash: Option<String>,
}

impl Search {
    pub fn parse(text: &str) -> Search {
        let mut s = Search::default();
        for word in split_quoted(text) {
            let (key, value) = match word.split_once(':') {
                Some((k, v)) => (k.to_ascii_lowercase(), v.to_string()),
                None => (String::new(), String::new()),
            };
            let some = |v: String| Some(v).filter(|v| !v.is_empty());
            match key.as_str() {
                "author" => s.authors.extend(some(value)),
                "file" | "path" => s.files.extend(some(value)),
                "change" | "code" => s.change = some(value).or(s.change),
                "after" | "since" => s.after = some(value).or(s.after),
                "before" | "until" => s.before = some(value).or(s.before),
                "message" => s.words.extend(some(value)),
                "commit" => s.hash = some(value).or(s.hash),
                _ => {
                    if let Some(name) = word.strip_prefix('@') {
                        s.authors.extend(some(name.to_string()));
                    } else if let Some(hash) = word.strip_prefix('#').filter(|h| is_hex(h, 7)) {
                        s.hash = Some(hash.to_string());
                    } else if is_hex(&word, 7) && word.bytes().any(|b| b.is_ascii_digit()) {
                        s.hash = Some(word);
                    } else if !word.is_empty() {
                        s.words.push(word);
                    }
                }
            }
        }
        s
    }

    pub fn is_empty(&self) -> bool {
        *self == Search::default()
    }
}

fn is_hex(s: &str, least: usize) -> bool {
    (least..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `text` at its spaces, except inside double quotes (which go).
fn split_quoted(text: &str) -> Vec<String> {
    let (mut out, mut word, mut quoted) = (Vec::new(), String::new(), false);
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
            }
            c => word.push(c),
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphQuery {
    pub scope: Scope,
    pub search: Search,
    /// The history of one file (through its renames), or of some of its lines (from 1).
    pub file: Option<(PathBuf, Option<RangeInclusive<u32>>)>,
    pub skip: usize,
    pub limit: usize,
}

impl GraphQuery {
    /// The commits form a graph: nothing was left out between them.
    pub fn is_connected(&self) -> bool {
        self.search.is_empty() && self.file.is_none()
    }
}

/// The arguments of the log for `q`.
pub fn graph_args(q: &GraphQuery) -> Vec<String> {
    let mut args: Vec<String> = [
        "-c",
        "i18n.logOutputEncoding=UTF-8",
        "-c",
        "log.showSignature=false",
        "log",
        "-z",
        "--decorate=full",
        FORMAT,
    ]
    .map(String::from)
    .into();
    args.push(format!("-n{}", q.limit.max(1)));
    if q.skip > 0 {
        args.push(format!("--skip={}", q.skip));
    }
    if q.is_connected() {
        // A commit never comes before its children, and branches stay together by date.
        args.push("--date-order".into());
    }
    let s = &q.search;
    if !s.words.is_empty() || !s.authors.is_empty() {
        args.extend(["-i".into(), "--fixed-strings".into(), "--all-match".into()]);
    }
    args.extend(s.words.iter().map(|w| format!("--grep={w}")));
    args.extend(s.authors.iter().map(|a| format!("--author={a}")));
    if let Some(change) = &s.change {
        args.push(format!("-S{change}"));
    }
    args.extend(s.after.iter().map(|d| format!("--since={d}")));
    args.extend(s.before.iter().map(|d| format!("--until={d}")));
    if let Some((path, lines)) = &q.file {
        match lines {
            // `-L` follows the lines through renames by itself and takes no pathspec.
            Some(l) => args.extend([
                format!("-L{},{}:{}", l.start(), l.end(), path.display()),
                "-s".into(),
            ]),
            None => args.push("--follow".into()),
        }
    }
    args.push("--end-of-options".into());
    match (&s.hash, &q.scope) {
        (Some(hash), _) => {
            args.insert(args.len() - 1, "--no-walk".into());
            args.push(hash.clone());
        }
        (None, Scope::Refs(refs)) => args.extend(refs.iter().cloned()),
        (None, Scope::Head) => args.push("HEAD".into()),
        (None, Scope::All) => {
            // The line or file is the one of what is checked out.
            let at = args.len() - 1;
            if q.file.is_none() {
                args.splice(
                    at..at,
                    ["--branches", "--remotes", "--tags"].map(String::from),
                );
            }
            args.push("HEAD".into());
        }
    }
    args.push("--".into());
    match &q.file {
        Some((path, None)) => args.push(path.display().to_string()),
        Some((_, Some(_))) => {}
        None => args.extend(s.files.iter().map(|f| file_glob(f))),
    }
    args
}

/// `file:` finds a name anywhere in the tree: `*.rs`, `main.rs`, `src/main`.
fn file_glob(file: &str) -> String {
    if file.contains(['*', '?', '[']) {
        format!(":(icase,glob)**/{}", file.trim_start_matches('/'))
    } else {
        format!(":(icase)*{file}*")
    }
}

fn parse_labels(text: &str) -> Vec<Label> {
    let mut out = Vec::new();
    for part in text.split(", ").filter(|p| !p.is_empty()) {
        let (kind, name) = if let Some(r) = part.strip_prefix("HEAD -> refs/heads/") {
            (LabelKind::Current, r)
        } else if let Some(r) = part.strip_prefix("refs/heads/") {
            (LabelKind::Local, r)
        } else if let Some(r) = part.strip_prefix("tag: refs/tags/") {
            (LabelKind::Tag, r)
        } else if let Some(r) = part.strip_prefix("refs/remotes/") {
            if r.ends_with("/HEAD") {
                continue;
            }
            (LabelKind::Remote, r)
        } else if part == "HEAD" {
            (LabelKind::DetachedHead, part)
        } else {
            continue;
        };
        out.push(Label {
            kind,
            name: name.to_string(),
        });
    }
    out.sort_by_key(|l| l.kind);
    out
}

/// The records of a log written with [`FORMAT`]. One that is cut short is skipped.
pub fn parse_graph(stdout: &[u8]) -> Vec<GraphCommit> {
    let text = String::from_utf8_lossy(stdout);
    text.split('\0')
        .filter_map(|record| {
            let mut f = record.trim_start_matches('\n').splitn(8, '\x1f');
            Some(GraphCommit {
                hash: f.next().filter(|h| is_hex(h, 40))?.to_string(),
                parents: f.next()?.split_whitespace().map(String::from).collect(),
                author: f.next()?.to_string(),
                email: f.next()?.to_string(),
                author_date: f.next()?.parse().ok()?,
                commit_date: f.next()?.parse().ok()?,
                labels: parse_labels(f.next()?),
                subject: f.next()?.trim_end_matches('\n').to_string(),
            })
        })
        .collect()
}

impl Repository {
    /// The commits of `q`, newest first. A repository with no commit yet has none, and
    /// neither has a hash nobody knows.
    pub fn graph(&self, q: &GraphQuery) -> Result<Vec<GraphCommit>, ScmError> {
        let args = graph_args(q);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        // `file:` is a pattern; the app's git calls take paths literally unless told.
        let literal = if q.file.is_some() { "1" } else { "0" };
        let env = [("GIT_LITERAL_PATHSPECS", OsStr::new(literal))];
        match self.run_env(&args, &env, GIT_TIMEOUT) {
            Ok(out) => Ok(parse_graph(&out)),
            Err(ScmError::Git { stderr, .. })
                if [
                    "does not have any commits yet",
                    "ambiguous argument 'HEAD'",
                    "bad revision 'HEAD'",
                ]
                .iter()
                .any(|m| stderr.contains(m))
                    || (q.search.hash.is_some()
                        && (stderr.contains("bad revision")
                            || stderr.contains("ambiguous argument")
                            || stderr.contains("bad object"))) =>
            {
                Ok(Vec::new())
            }
            Err(e) => Err(e),
        }
    }
}

/// A line of the graph at a row's edge: its lane, and its color's number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Strand {
    pub lane: u16,
    pub color: u16,
}

/// How a commit's row is drawn.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphRow {
    pub lane: u16,
    pub color: u16,
    /// Lines that run by, top to bottom.
    pub pass: Vec<Strand>,
    /// Lines from the row's top into the commit: its children.
    pub from: Vec<Strand>,
    /// Lines from the commit to the row's bottom: its parents.
    pub to: Vec<Strand>,
    /// How many lanes the row uses.
    pub width: u16,
}

/// Gives each commit its row. Feed it the commits in the log's order.
#[derive(Clone, Debug, Default)]
pub struct GraphLayout {
    /// What each lane waits for, and its color.
    lanes: Vec<Option<(String, u16)>>,
    colors: u16,
}

impl GraphLayout {
    fn free_lane(&mut self) -> usize {
        match self.lanes.iter().position(Option::is_none) {
            Some(at) => at,
            None => {
                self.lanes.push(None);
                self.lanes.len() - 1
            }
        }
    }

    fn next_color(&mut self) -> u16 {
        let color = self.colors;
        self.colors = self.colors.wrapping_add(1);
        color
    }

    pub fn row(&mut self, commit: &GraphCommit) -> GraphRow {
        let waits: Vec<usize> = (0..self.lanes.len())
            .filter(|&i| matches!(&self.lanes[i], Some((h, _)) if *h == commit.hash))
            .collect();
        let before = self.lanes.len();
        let strand = |lane: usize, color| Strand {
            lane: lane as u16,
            color,
        };
        let from: Vec<Strand> = waits
            .iter()
            .filter_map(|&i| Some(strand(i, self.lanes[i].as_ref()?.1)))
            .collect();
        let pass: Vec<Strand> = (0..before)
            .filter(|i| !waits.contains(i))
            .filter_map(|i| Some(strand(i, self.lanes[i].as_ref()?.1)))
            .collect();
        for &i in &waits {
            self.lanes[i] = None;
        }
        let (lane, color) = match waits.first() {
            Some(&i) => (i, from[0].color),
            None => (self.free_lane(), self.next_color()),
        };
        let mut to = Vec::with_capacity(commit.parents.len());
        for (n, parent) in commit.parents.iter().enumerate() {
            if n == 0 {
                self.lanes[lane] = Some((parent.clone(), color));
                to.push(strand(lane, color));
                continue;
            }
            let known = self
                .lanes
                .iter()
                .position(|l| matches!(l, Some((h, _)) if h == parent));
            let at = known.unwrap_or_else(|| {
                let at = self.free_lane();
                let color = self.next_color();
                self.lanes[at] = Some((parent.clone(), color));
                at
            });
            if let Some((_, color)) = &self.lanes[at] {
                to.push(strand(at, *color));
            }
        }
        let width = before.max(self.lanes.len()).max(lane + 1) as u16;
        while matches!(self.lanes.last(), Some(None)) {
            self.lanes.pop();
        }
        GraphRow {
            lane: lane as u16,
            color,
            pass,
            from,
            to,
            width,
        }
    }
}

/// Rows of commits that do not form a graph: a dot each.
pub fn loose_rows(count: usize) -> Vec<GraphRow> {
    let row = GraphRow {
        width: 1,
        ..Default::default()
    };
    vec![row; count]
}

/// Where each commit is, by hash.
pub fn index_of(commits: &[GraphCommit]) -> HashMap<&str, usize> {
    commits
        .iter()
        .enumerate()
        .map(|(i, c)| (c.hash.as_str(), i))
        .collect()
}
