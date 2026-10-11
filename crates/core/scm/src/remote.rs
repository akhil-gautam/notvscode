//! The remotes of a repository and how far its branch is from its upstream: the read-only
//! half of the remote operations (`getRemotesGit` and `getBranch` of the git extension,
//! bundle offsets 402749 and 403538).
use crate::{Repository, ScmError};
use regex::Regex;
use std::{sync::LazyLock, time::Duration};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    pub name: String,
    pub fetch_url: Option<String>,
    pub push_url: Option<String>,
    /// No push URL, or `no_push` as one (`pushurl = no_push`).
    pub is_read_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upstream {
    pub remote: String,
    /// The branch on the remote, without `refs/heads/`.
    pub name: String,
    /// Commits the branch has that the upstream lacks; `None` when the upstream is gone.
    pub ahead: Option<u32>,
    pub behind: Option<u32>,
    /// `[gone]`: the remote branch no longer exists. VS Code treats such a branch as having
    /// no upstream; the flag lets a caller do the same (Publish instead of Sync).
    pub gone: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BranchInfo {
    /// `None` on a detached HEAD.
    pub name: Option<String>,
    /// The commit, empty on a branch without one (before the first commit).
    pub commit: String,
    pub upstream: Option<Upstream>,
}

const GIT_VERSION_TIMEOUT: Duration = Duration::from_secs(10);

/// `git --version`: `git version 2.39.3 (Apple Git-146)` is `(2, 39, 3)`. `None` without git.
pub fn git_version() -> Option<(u32, u32, u32)> {
    let out = nv_git::output(None, &["--version"], &[], None, GIT_VERSION_TIMEOUT).ok()?;
    out.status
        .success()
        .then(|| parse_git_version(&String::from_utf8_lossy(&out.stdout)))
        .flatten()
}

pub fn parse_git_version(text: &str) -> Option<(u32, u32, u32)> {
    let version = text.trim().strip_prefix("git version ")?;
    let mut parts = version
        .split_whitespace()
        .next()?
        .split('.')
        .map(|p| p.parse::<u32>().ok());
    let major = parts.next()??;
    let minor = parts.next().flatten().unwrap_or(0);
    let patch = parts.next().flatten().unwrap_or(0);
    Some((major, minor, patch))
}

/// `git remote --verbose`: one line per URL, `name<TAB>url (fetch|push)`.
fn parse_remotes(out: &str) -> Vec<Remote> {
    let mut remotes: Vec<Remote> = Vec::new();
    for line in out.lines().filter(|l| !l.trim().is_empty()) {
        let mut words = line.split_whitespace();
        let (Some(name), Some(url), Some(kind)) = (words.next(), words.next(), words.next()) else {
            continue;
        };
        let at = match remotes.iter().position(|r| r.name == name) {
            Some(at) => at,
            None => {
                remotes.push(Remote {
                    name: name.to_string(),
                    fetch_url: None,
                    push_url: None,
                    is_read_only: false,
                });
                remotes.len() - 1
            }
        };
        let remote = &mut remotes[at];
        if kind.to_ascii_lowercase().contains("fetch") {
            remote.fetch_url = Some(url.to_string());
        } else {
            if !kind.to_ascii_lowercase().contains("push") {
                remote.fetch_url = Some(url.to_string());
            }
            remote.push_url = Some(url.to_string());
        }
    }
    for remote in &mut remotes {
        remote.is_read_only = remote.push_url.as_deref().is_none_or(|u| u == "no_push");
    }
    remotes
}

static TRACK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[(?:ahead ([0-9]+))?[,\s]*(?:behind ([0-9]+))?\]|\[gone\]").expect("fixed")
});

const FORMAT: &str = "--format=%(refname)%00%(upstream:short)%00%(objectname)%00%(upstream:track)%00%(upstream:remotename)%00%(upstream:remoteref)";

/// The local branch in the first `for-each-ref` line, if that line is one.
fn parse_branch(out: &str) -> Option<(String, BranchInfo)> {
    let line = out.lines().next()?.trim();
    let mut fields = line.split('\0');
    let refname = fields.next()?.strip_prefix("refs/heads/")?;
    let short = fields.next().unwrap_or("");
    let commit = fields.next().unwrap_or("");
    let track = fields.next().unwrap_or("");
    let remote_name = fields.next().unwrap_or("");
    let remote_ref = fields.next().unwrap_or("");
    let upstream = (!short.is_empty()).then(|| {
        let slash = short.find('/');
        let name = match remote_ref.strip_prefix("refs/heads/") {
            Some(name) if !remote_ref.is_empty() => name.to_string(),
            _ => slash.map_or(short, |at| &short[at + 1..]).to_string(),
        };
        let remote = if remote_name.is_empty() {
            slash.map_or("", |at| &short[..at]).to_string()
        } else {
            remote_name.to_string()
        };
        let gone = track == "[gone]";
        let counts = TRACK.captures(track).filter(|_| !gone);
        let count = |i| {
            counts
                .as_ref()
                .and_then(|c| c.get(i))
                .and_then(|m| m.as_str().parse().ok())
                .unwrap_or(0)
        };
        Upstream {
            remote,
            name,
            ahead: (!gone).then(|| count(1)),
            behind: (!gone).then(|| count(2)),
            gone,
        }
    });
    Some((
        refname.to_string(),
        BranchInfo {
            name: Some(refname.to_string()),
            commit: commit.to_string(),
            upstream,
        },
    ))
}

impl Repository {
    /// `git remote --verbose`.
    pub fn remotes(&self) -> Result<Vec<Remote>, ScmError> {
        let out = self.git(&["remote", "--verbose"])?;
        Ok(parse_remotes(&String::from_utf8_lossy(&out)))
    }

    /// The checked-out branch and its upstream, or the detached commit.
    pub fn branch_info(&self) -> Result<BranchInfo, ScmError> {
        let name = match self.git(&["symbolic-ref", "--short", "HEAD"]) {
            Ok(out) => String::from_utf8_lossy(&out).trim().to_string(),
            // A detached HEAD is no symbolic ref.
            Err(ScmError::Git { .. }) => {
                let commit = self.git(&["rev-parse", "HEAD"])?;
                return Ok(BranchInfo {
                    name: None,
                    commit: String::from_utf8_lossy(&commit).trim().to_string(),
                    upstream: None,
                });
            }
            Err(e) => return Err(e),
        };
        let heads = format!("refs/heads/{name}");
        let remotes = format!("refs/remotes/{name}");
        let out = self.git(&["for-each-ref", FORMAT, &heads, &remotes])?;
        // An unborn branch has no ref yet.
        Ok(parse_branch(&String::from_utf8_lossy(&out))
            .map(|(_, info)| info)
            .unwrap_or(BranchInfo {
                name: Some(name),
                commit: String::new(),
                upstream: None,
            }))
    }

    /// `git remote add <name> <url>`.
    pub fn add_remote(&self, name: &str, url: &str) -> Result<(), ScmError> {
        self.git(&["remote", "add", "--", name, url]).map(|_| ())
    }

    /// `git remote remove <name>`.
    pub fn remove_remote(&self, name: &str) -> Result<(), ScmError> {
        self.git(&["remote", "remove", "--", name]).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_lines_fold_into_remotes() {
        let out = "origin\thttps://x/a.git (fetch)\norigin\thttps://x/a.git (push)\nro\thttps://x/b.git (fetch)\nro\tno_push (push)\nfetchonly\thttps://x/c.git (fetch)\n";
        let remotes = parse_remotes(out);
        assert_eq!(remotes.len(), 3);
        assert!(!remotes[0].is_read_only);
        assert_eq!(remotes[0].push_url.as_deref(), Some("https://x/a.git"));
        assert!(remotes[1].is_read_only);
        assert!(remotes[2].is_read_only && remotes[2].push_url.is_none());
    }

    #[test]
    fn the_track_field_gives_the_counts() {
        let line = |track: &str| {
            format!("refs/heads/main\0origin/main\0abc\0{track}\0origin\0refs/heads/main\n")
        };
        let up = |track: &str| parse_branch(&line(track)).unwrap().1.upstream.unwrap();
        assert_eq!(
            (
                up("[ahead 2, behind 1]").ahead,
                up("[ahead 2, behind 1]").behind
            ),
            (Some(2), Some(1))
        );
        assert_eq!(
            (up("[ahead 3]").ahead, up("[ahead 3]").behind),
            (Some(3), Some(0))
        );
        assert_eq!(
            (up("[behind 4]").ahead, up("[behind 4]").behind),
            (Some(0), Some(4))
        );
        assert_eq!((up("").ahead, up("").behind), (Some(0), Some(0)));
        let gone = up("[gone]");
        assert!(gone.gone && gone.ahead.is_none() && gone.behind.is_none());
    }

    #[test]
    fn the_upstream_falls_back_to_the_short_name_without_remote_fields() {
        let out = "refs/heads/feat\0origin/team/feat\0abc\0\0\0\n";
        let up = parse_branch(out).unwrap().1.upstream.unwrap();
        assert_eq!(
            (up.remote.as_str(), up.name.as_str()),
            ("origin", "team/feat")
        );
        let out = "refs/heads/feat\0\0abc\0\0\0\n";
        assert_eq!(parse_branch(out).unwrap().1.upstream, None);
        // A remote branch line is not a local branch.
        assert!(parse_branch("refs/remotes/origin/x\0\0abc\0\0\0\n").is_none());
    }
}
