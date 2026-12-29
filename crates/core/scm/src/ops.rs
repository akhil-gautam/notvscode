//! What the Source Control view does to a repository, with the git commands VS Code's Git
//! extension runs for each (`git.ts`): stage, unstage, discard, commit, the refs a branch
//! picker lists, checkout, a new branch, and a file's text in HEAD or the index.
use crate::{Repository, Resource, ScmError, Status};
use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    sync::LazyLock,
};

/// Paths per git invocation, so a long selection stays under the command line limit.
const PATHS_PER_CALL: usize = 100;

/// Where [`Repository::show`] reads a file from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rev {
    /// The staged version (`:path`).
    Index,
    /// The last commit (`HEAD:path`).
    Head,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RefKind {
    Head,
    RemoteHead,
    Tag,
}

/// A branch or tag (`git for-each-ref`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ref {
    pub kind: RefKind,
    /// `main`, `origin/main`, `v1.0`.
    pub name: String,
    pub commit: String,
    /// The commit's author, date and subject (VS Code's `commitDetails`), when git gave all
    /// of them and the commit has a parent.
    pub details: Option<CommitDetails>,
    /// A local branch's distance from its upstream, when it has one (`%(upstream:track)`).
    pub upstream: Option<Track>,
}

/// Commits a branch has that its upstream lacks (`ahead`), and the other way (`behind`);
/// both 0 when the upstream is gone, as VS Code reads `[gone]`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Track {
    pub ahead: u32,
    pub behind: u32,
}

impl Track {
    /// `%(upstream:track)`: `[ahead 1, behind 2]`, `[ahead 1]`, `[gone]`; empty (no
    /// upstream, or none to report) gives `None`.
    fn parse(field: &str) -> Option<Track> {
        if field.is_empty() {
            return None;
        }
        let inner = field.trim().trim_start_matches('[').trim_end_matches(']');
        let mut track = Track::default();
        for part in inner.split(',') {
            let count = |word: &str| part.trim().strip_prefix(word)?.trim().parse().ok();
            if let Some(n) = count("ahead") {
                track.ahead = n;
            } else if let Some(n) = count("behind") {
                track.behind = n;
            }
        }
        Some(track)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitDetails {
    pub author: String,
    pub subject: String,
    /// The committer date, in seconds since the epoch.
    pub date: i64,
}

/// VS Code's `fromNow(date, appendAgoLabel: true, useFullTimeWords: true)` for a date `then`
/// seen at `now` (both in seconds): "now" under 30 seconds, "5 minutes ago", "2 days ago",
/// and a future date as "in 3 hrs".
pub fn from_now(then: i64, now: i64) -> String {
    let seconds = now.saturating_sub(then);
    if seconds < -30 {
        return format!("in {}", ago_text(seconds.saturating_neg(), false));
    }
    if seconds < 30 {
        return "now".into();
    }
    ago_text(seconds, true)
}

/// VS Code's `fromNow(date)` with no flags (the stash picker's description): the short words
/// without "ago" ("5 mins"), "now" under 30 seconds, a future date as "in 3 hrs".
pub fn short_from_now(then: i64, now: i64) -> String {
    let seconds = now.saturating_sub(then);
    if seconds < -30 {
        return format!("in {}", ago_text(seconds.saturating_neg(), false));
    }
    if seconds < 30 {
        return "now".into();
    }
    ago_text(seconds, false)
}

/// `fromNow`'s amount: full words with "ago", else the short words (VS Code's
/// `useFullTimeWords` is only passed with `appendAgoLabel`).
fn ago_text(seconds: i64, ago: bool) -> String {
    const UNITS: [(i64, &str, &str); 7] = [
        (1, "second", "sec"),
        (60, "minute", "min"),
        (3600, "hour", "hr"),
        (86_400, "day", "day"),
        (7 * 86_400, "week", "wk"),
        (30 * 86_400, "month", "mo"),
        (365 * 86_400, "year", "yr"),
    ];
    let unit = UNITS
        .iter()
        .rposition(|(size, _, _)| seconds >= *size)
        .unwrap_or(0);
    let (size, full, short) = UNITS[unit];
    let n = seconds / size;
    let word = if ago { full } else { short };
    let plural = if n == 1 { "" } else { "s" };
    if ago {
        format!("{n} {word}{plural} ago")
    } else {
        format!("{n} {word}{plural}")
    }
}

impl Ref {
    /// The commit's short hash (`git.commitShortHashLength`: 7).
    pub fn short_commit(&self) -> &str {
        let end = self
            .commit
            .char_indices()
            .nth(7)
            .map_or(self.commit.len(), |(i, _)| i);
        &self.commit[..end]
    }
}

/// What git refuses in a ref name (VS Code's `sanitizeBranchName` pattern).
static INVALID_BRANCH_CHARS: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"^\.|/\.|\.\.|~|\^|:|/$|\.lock$|\.lock/|\\|\*|\s|^\s*$|\.$|\[|\]$")
        .expect("a valid pattern")
});

/// A branch name git accepts from what was typed: trimmed, leading dashes dropped, and each
/// invalid part replaced with `whitespace` (`git.branchWhitespaceChar`, `-`). Nothing left
/// is no name (VS Code's pattern would make it `-`, which git refuses).
pub fn sanitize_branch_name(name: &str, whitespace: &str) -> String {
    let name = name.trim().trim_start_matches('-');
    if name.is_empty() {
        return String::new();
    }
    INVALID_BRANCH_CHARS
        .replace_all(name, regex::NoExpand(whitespace))
        .into_owned()
}

/// A remote name from what was typed, exactly the bundle's `JR`: trimmed, each invalid part
/// replaced with `-`; a leading `-` stays (git then refuses it). Nothing typed is no name.
pub fn sanitize_remote_name(name: &str) -> String {
    let name = name.trim();
    if name.is_empty() {
        return String::new();
    }
    INVALID_BRANCH_CHARS
        .replace_all(name, regex::NoExpand("-"))
        .into_owned()
}

impl Repository {
    /// `path` relative to the root; `None` outside the repository. Another spelling of a path
    /// in it (`/var/…` for `/private/var/…`) is compared through its folder's real path, since
    /// the file itself may be gone.
    pub(crate) fn relative(&self, path: &Path) -> Option<PathBuf> {
        let rel = match path.strip_prefix(self.root()) {
            Ok(rel) => rel.to_path_buf(),
            Err(_) => {
                let real = path.parent()?.canonicalize().ok()?.join(path.file_name()?);
                real.strip_prefix(self.root()).ok()?.to_path_buf()
            }
        };
        (!rel.as_os_str().is_empty()).then_some(rel)
    }

    /// Run `git <args> -- <paths>` in chunks. A path outside the repository is an error, not
    /// a silent success.
    fn with_paths(&self, args: &[&str], paths: &[PathBuf]) -> Result<(), ScmError> {
        let rel = paths
            .iter()
            .map(|p| {
                self.relative(p).ok_or_else(|| ScmError::OutsideRepository {
                    path: p.clone(),
                    root: self.root().to_path_buf(),
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        for chunk in rel.chunks(PATHS_PER_CALL) {
            let mut all: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
            all.push(OsStr::new("--"));
            all.extend(chunk.iter().map(|p| p.as_os_str()));
            self.git(&all)?;
        }
        Ok(())
    }

    /// `git.stage`: `git add -A -- paths` (a deleted file's removal is staged too).
    pub fn stage(&self, paths: &[PathBuf]) -> Result<(), ScmError> {
        self.with_paths(&["add", "-A"], paths)
    }

    /// `git.unstage`: `git reset -q HEAD -- paths`; before the first commit there is no HEAD
    /// and the files leave the index (`git rm --cached -r`).
    pub fn unstage(&self, paths: &[PathBuf]) -> Result<(), ScmError> {
        if self.head()?.commit.is_some() {
            self.with_paths(&["reset", "-q", "HEAD"], paths)
        } else {
            self.with_paths(&["rm", "--cached", "-r", "-q"], paths)
        }
    }

    /// `git.clean`: untracked files are deleted (`git clean -f -q`), tracked ones get their
    /// staged text back (`git checkout -q`).
    pub fn clean(&self, resources: &[Resource]) -> Result<(), ScmError> {
        let (untracked, tracked): (Vec<&Resource>, Vec<&Resource>) = resources
            .iter()
            .partition(|r| matches!(r.status, Status::Untracked | Status::Ignored));
        let paths = |rs: Vec<&Resource>| rs.into_iter().map(|r| r.path.clone()).collect::<Vec<_>>();
        self.with_paths(&["clean", "-f", "-q"], &paths(untracked))?;
        self.with_paths(&["checkout", "-q"], &paths(tracked))
    }

    /// `git.commit`: `git commit --quiet --allow-empty-message --file -` with the message on
    /// stdin; `all` commits every tracked change (smart commit, `--all`). With
    /// `require_user_config` (`git.requireGitUserConfig`) git is told not to guess an
    /// identity.
    pub fn commit(
        &self,
        message: &str,
        all: bool,
        require_user_config: bool,
    ) -> Result<(), ScmError> {
        let mut args = vec!["commit", "--quiet", "--allow-empty-message", "--file", "-"];
        if all {
            args.push("--all");
        }
        self.git_commit(&args, message.as_bytes(), require_user_config)
            .map(|_| ())
    }

    /// `git.commit` with nothing to commit, answered "Create Empty Commit":
    /// `--allow-empty`.
    pub fn commit_empty(&self, message: &str, require_user_config: bool) -> Result<(), ScmError> {
        let args = [
            "commit",
            "--quiet",
            "--allow-empty-message",
            "--allow-empty",
            "--file",
            "-",
        ];
        self.git_commit(&args, message.as_bytes(), require_user_config)
            .map(|_| ())
    }

    /// Branches, remote branches and tags, most recently committed first
    /// (`git.branchSortOrder`: `committerdate`). A remote's `HEAD` alias is left out.
    pub fn refs(&self) -> Result<Vec<Ref>, ScmError> {
        let out = self.git(&[
            "for-each-ref",
            "--sort=-committerdate",
            // VS Code's format with `includeCommitDetails` (a tag's `*` fields are its
            // commit's).
            "--format=%(refname)%00%(objectname)%00%(*objectname)%00%(parent)%00%(*parent)\
             %00%(authorname)%00%(*authorname)%00%(committerdate:unix)\
             %00%(*committerdate:unix)%00%(subject)%00%(*subject)%00%(upstream:track)",
            "refs/heads",
            "refs/remotes",
            "refs/tags",
        ])?;
        let text = String::from_utf8_lossy(&out);
        let mut refs = Vec::new();
        for line in text.lines() {
            let mut parts = line.split('\0');
            let (Some(name), Some(object)) = (parts.next(), parts.next()) else {
                continue;
            };
            // An annotated tag's commit is the peeled object.
            let peeled = parts.next().filter(|p| !p.is_empty());
            let mut field = || parts.next().unwrap_or_default();
            let mut pair = || {
                let (own, tagged) = (field(), field());
                if tagged.is_empty() { own } else { tagged }
            };
            let (parents, author, date, subject) = (pair(), pair(), pair(), pair());
            let track = field();
            let details = (!parents.is_empty() && !author.is_empty() && !subject.is_empty())
                .then(|| date.parse().ok())
                .flatten()
                .map(|date| CommitDetails {
                    author: author.to_string(),
                    subject: subject.to_string(),
                    date,
                });
            let (kind, short) = if let Some(n) = name.strip_prefix("refs/heads/") {
                (RefKind::Head, n)
            } else if let Some(n) = name.strip_prefix("refs/remotes/") {
                if n.ends_with("/HEAD") {
                    continue;
                }
                (RefKind::RemoteHead, n)
            } else if let Some(n) = name.strip_prefix("refs/tags/") {
                (RefKind::Tag, n)
            } else {
                continue;
            };
            refs.push(Ref {
                kind,
                name: short.to_string(),
                commit: peeled.unwrap_or(object).to_string(),
                details,
                upstream: (kind == RefKind::Head)
                    .then(|| Track::parse(track))
                    .flatten(),
            });
        }
        Ok(refs)
    }

    /// `git checkout -q <treeish> --`: the name is only ever a revision, so a stale branch
    /// name cannot fall back to a pathspec and revert a file of that name.
    pub fn checkout(&self, treeish: &str) -> Result<(), ScmError> {
        self.git(&["checkout", "-q", treeish, "--"]).map(|_| ())
    }

    /// A detached checkout (`git checkout -q --detach <treeish>`).
    pub fn checkout_detached(&self, treeish: &str) -> Result<(), ScmError> {
        self.git(&["checkout", "-q", "--detach", treeish])
            .map(|_| ())
    }

    /// A new local branch tracking remote branch `remote` (`git checkout -q --track`).
    pub fn checkout_tracking(&self, remote: &str) -> Result<(), ScmError> {
        self.git(&["checkout", "-q", "--track", remote]).map(|_| ())
    }

    /// The local branches whose upstream is `remote` (`findTrackingBranches`).
    pub fn tracking_branches(&self, remote: &str) -> Result<Vec<String>, ScmError> {
        let out = self.git(&[
            "for-each-ref",
            "--format",
            "%(refname:short)%00%(upstream:short)",
            "refs/heads",
        ])?;
        Ok(String::from_utf8_lossy(&out)
            .lines()
            .filter_map(|l| l.trim().split_once('\0'))
            .filter(|(_, upstream)| *upstream == remote)
            .map(|(name, _)| name.to_string())
            .collect())
    }

    /// `git.branch`: `git checkout -q -b <name> --no-track`, from `from` or HEAD.
    pub fn create_branch(&self, name: &str, from: Option<&str>) -> Result<(), ScmError> {
        let mut args = vec!["checkout", "-q", "-b", name, "--no-track"];
        args.extend(from);
        self.git(&args).map(|_| ())
    }

    /// The file's bytes in the index or HEAD (`git show --textconv <rev>:<path>`); `None`
    /// when it is not there (new, untracked, or no commit yet).
    pub fn show(&self, rev: Rev, path: &Path) -> Result<Option<Vec<u8>>, ScmError> {
        let Some(rel) = self.relative(path) else {
            return Ok(None);
        };
        let mut spec = OsString::from(match rev {
            Rev::Index => ":",
            Rev::Head => "HEAD:",
        });
        spec.push(&rel);
        match self.git(&[OsStr::new("show"), OsStr::new("--textconv"), &spec]) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(ScmError::Git { stderr, .. }) if not_in_rev(&stderr) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The index entries (`<mode> <object> <stage>`, one line per unmerged stage) for `paths`
    /// in as few `git ls-files --stage -z` calls as their path count allows, keyed by the
    /// input `PathBuf`. A path absent from the index is absent from the map.
    pub fn index_entries(
        &self,
        paths: &[PathBuf],
    ) -> Result<std::collections::HashMap<PathBuf, String>, ScmError> {
        use std::os::unix::ffi::OsStrExt;
        let mut rel_to_abs = std::collections::HashMap::new();
        let mut rels = Vec::new();
        for p in paths {
            if let Some(rel) = self.relative(p) {
                rel_to_abs.insert(rel.clone(), p.clone());
                rels.push(rel);
            }
        }
        let mut by_rel: std::collections::HashMap<PathBuf, String> = Default::default();
        for chunk in rels.chunks(PATHS_PER_CALL) {
            let mut args: Vec<OsString> = vec![
                "ls-files".into(),
                "--stage".into(),
                "-z".into(),
                "--".into(),
            ];
            args.extend(chunk.iter().map(|r| r.clone().into_os_string()));
            let out = self.git(&args)?;
            for rec in out.split(|b| *b == 0).filter(|r| !r.is_empty()) {
                let Some(tab) = rec.iter().position(|b| *b == b'\t') else {
                    continue;
                };
                let meta = String::from_utf8_lossy(&rec[..tab]);
                let rel = PathBuf::from(OsStr::from_bytes(&rec[tab + 1..]));
                by_rel
                    .entry(rel)
                    .and_modify(|s| {
                        s.push('\n');
                        s.push_str(&meta);
                    })
                    .or_insert_with(|| meta.into_owned());
            }
        }
        Ok(rel_to_abs
            .into_iter()
            .filter_map(|(rel, abs)| by_rel.remove(&rel).map(|entry| (abs, entry)))
            .collect())
    }
}

/// git's words for "that path is not in that version" (new, untracked, conflicted, or no
/// commit yet); any other failure of `git show` is an error, not an empty file.
fn not_in_rev(stderr: &str) -> bool {
    [
        "does not exist",
        "exists on disk, but not in",
        "is in the index, but not at stage",
        "invalid object name 'HEAD'",
    ]
    .iter()
    .any(|m| stderr.contains(m))
}
