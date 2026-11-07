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
    /// Commits the branch has that the upstream lacks, and the other way: 0 when git says
    /// nothing. An upstream whose remote branch is gone is no upstream at all (`getBranch`).
    pub ahead: u32,
    pub behind: u32,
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

/// `git remote --verbose`: one line per URL, `name<TAB>url (fetch|push)`. The URL may hold
/// spaces: the name ends at the tab, the kind starts at the last ` (`.
fn parse_remotes(out: &str) -> Vec<Remote> {
    let mut remotes: Vec<Remote> = Vec::new();
    for line in out.lines().filter(|l| !l.trim().is_empty()) {
        let Some((name, rest)) = line.split_once(['\t', ' ']) else {
            continue;
        };
        let rest = rest.trim();
        let Some(at) = rest.rfind(" (") else { continue };
        let (url, kind) = (rest[..at].trim(), &rest[at + 1..]);
        if url.is_empty() {
            continue;
        }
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
    let upstream = (!short.is_empty() && track != "[gone]").then(|| {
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
        let counts = TRACK.captures(track);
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
            ahead: count(1),
            behind: count(2),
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

/// The remotes in a git config file, in the order of their sections (`getRemotesFS`, `Ik`):
/// `[remote "name"]` with `url`, and `pushurl` which falls back to `url`. Includes are not
/// followed, as in VS Code.
fn parse_config_remotes(text: &str) -> Vec<Remote> {
    let mut remotes: Vec<Remote> = Vec::new();
    let mut current: Option<usize> = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(header) = line.strip_prefix('[') {
            current = None;
            let Some(header) = header.split(']').next() else {
                continue;
            };
            let (section, sub) = match header.split_once(char::is_whitespace) {
                Some((section, sub)) => (section, sub.trim()),
                None => (header, ""),
            };
            let name = sub.strip_prefix('"').and_then(|n| n.strip_suffix('"'));
            if let (true, Some(name)) = (section.eq_ignore_ascii_case("remote"), name) {
                let at = remotes
                    .iter()
                    .position(|r| r.name == name)
                    .unwrap_or_else(|| {
                        remotes.push(Remote {
                            name: name.to_string(),
                            fetch_url: None,
                            push_url: None,
                            is_read_only: false,
                        });
                        remotes.len() - 1
                    });
                current = Some(at);
            }
        } else if let (Some(at), Some((key, value))) = (current, line.split_once('=')) {
            // The first value of a key wins, as in the extension (GE ~372000).
            let slot = match key.trim().to_ascii_lowercase().as_str() {
                "url" => &mut remotes[at].fetch_url,
                "pushurl" => &mut remotes[at].push_url,
                _ => continue,
            };
            if slot.is_none() {
                *slot = Some(config_value(value));
            }
        }
    }
    for remote in &mut remotes {
        if remote.push_url.is_none() {
            remote.push_url = remote.fetch_url.clone();
        }
        remote.is_read_only = remote.push_url.as_deref().is_none_or(|u| u == "no_push");
    }
    remotes
}

/// A config value: trimmed, a trailing `#`/`;` comment cut outside quotes, quotes removed.
fn config_value(raw: &str) -> String {
    let mut out = String::new();
    let mut quoted = false;
    for c in raw.trim().chars() {
        match c {
            '"' => quoted = !quoted,
            '#' | ';' if !quoted => break,
            _ => out.push(c),
        }
    }
    out.trim_end().to_string()
}

/// The version of the git on `PATH`, asked once.
pub fn cached_git_version() -> Option<(u32, u32, u32)> {
    static VERSION: std::sync::OnceLock<Option<(u32, u32, u32)>> = std::sync::OnceLock::new();
    *VERSION.get_or_init(git_version)
}

impl Repository {
    /// The remotes: read from the repository's `config` as VS Code does (no process), and
    /// from `git remote --verbose` when that file cannot be read.
    pub fn remotes(&self) -> Result<Vec<Remote>, ScmError> {
        // A linked worktree keeps its config in the common directory.
        let common = std::fs::read_to_string(self.git_dir().join("commondir"))
            .ok()
            .map(|c| self.git_dir().join(c.trim()))
            .unwrap_or_else(|| self.git_dir().to_path_buf());
        if let Ok(text) = std::fs::read_to_string(common.join("config")) {
            return Ok(parse_config_remotes(&text));
        }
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
        // The same case-insensitive ref match VS Code asks for on macOS (git 2.12 and later).
        let ignore_case = cfg!(target_os = "macos") && cached_git_version() >= Some((2, 12, 0));
        let mut args = vec!["for-each-ref", FORMAT];
        if ignore_case {
            args.push("--ignore-case");
        }
        args.extend([heads.as_str(), remotes.as_str()]);
        let out = self.git(&args)?;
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
    fn config_remotes_read_urls_and_the_push_fallback() {
        let text = "[core]\n\tbare = false\n[remote \"origin\"]\n\turl = /Users/me/My Repos/a.git # note\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n[remote \"ro\"]\n\turl = https://x/b.git\n\tpushurl = no_push\n[remote \"bare\"]\n\tfetch = x\n[branch \"main\"]\n\tremote = origin\n";
        let remotes = parse_config_remotes(text);
        assert_eq!(remotes.len(), 3);
        assert_eq!(
            remotes[0].fetch_url.as_deref(),
            Some("/Users/me/My Repos/a.git")
        );
        assert_eq!(remotes[0].push_url, remotes[0].fetch_url);
        assert!(!remotes[0].is_read_only);
        assert!(remotes[1].is_read_only);
        assert!(remotes[2].is_read_only && remotes[2].fetch_url.is_none());
    }

    /// FW-9 (C1 N-5): the extension keeps the first value of a key (GE ~372000:
    /// `!Object.keys(r.properties).includes(a[1]) && (r.properties[a[1]] = a[2])`).
    #[test]
    fn config_remotes_keep_the_first_url_and_pushurl() {
        let text =
            "[remote \"origin\"]\n\turl = first\n\turl = second\n\tpushurl = p1\n\tpushurl = p2\n";
        let remotes = parse_config_remotes(text);
        assert_eq!(remotes[0].fetch_url.as_deref(), Some("first"));
        assert_eq!(remotes[0].push_url.as_deref(), Some("p1"));
    }

    #[test]
    fn verbose_lines_with_spaces_in_the_url_parse() {
        let out =
            "origin\t/Users/me/My Repos/a.git (fetch)\norigin\t/Users/me/My Repos/a.git (push)\n";
        let remotes = parse_remotes(out);
        assert_eq!(remotes.len(), 1);
        assert_eq!(
            remotes[0].fetch_url.as_deref(),
            Some("/Users/me/My Repos/a.git")
        );
        assert_eq!(
            remotes[0].push_url.as_deref(),
            Some("/Users/me/My Repos/a.git")
        );
    }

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
        let counts = |track: &str| (up(track).ahead, up(track).behind);
        assert_eq!(counts("[ahead 2, behind 1]"), (2, 1));
        assert_eq!(counts("[ahead 3]"), (3, 0));
        assert_eq!(counts("[behind 4]"), (0, 4));
        assert_eq!(counts(""), (0, 0));
        // A gone upstream is no upstream.
        assert_eq!(parse_branch(&line("[gone]")).unwrap().1.upstream, None);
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
