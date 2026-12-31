//! What a commit, or the way between two of them, changed; the branches, worktrees and people
//! of a repository.
use crate::{Repository, ScmError, git::GIT_TIMEOUT};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FileStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
}

impl FileStatus {
    pub fn letter(self) -> &'static str {
        match self {
            FileStatus::Added => "A",
            FileStatus::Modified => "M",
            FileStatus::Deleted => "D",
            FileStatus::Renamed => "R",
            FileStatus::Copied => "C",
            FileStatus::TypeChanged => "T",
        }
    }
}

/// One file of a change. Paths are relative to the repository's root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    pub status: FileStatus,
    pub path: PathBuf,
    /// The name before a rename or a copy.
    pub old_path: Option<PathBuf>,
    /// `None` for a binary file.
    pub lines: Option<(u32, u32)>,
}

/// `git diff --raw --numstat -z`: every raw record, then every count, in the same order.
pub fn parse_changed_files(stdout: &[u8]) -> Vec<ChangedFile> {
    let text = String::from_utf8_lossy(stdout);
    let mut tokens = text.split('\0').peekable();
    let mut files: Vec<ChangedFile> = Vec::new();
    let mut counted = 0;
    while let Some(token) = tokens.next() {
        if let Some(raw) = token.strip_prefix(':') {
            let letter = raw.rsplit(' ').next().and_then(|s| s.chars().next());
            let status = match letter {
                Some('A') => FileStatus::Added,
                Some('D') => FileStatus::Deleted,
                Some('R') => FileStatus::Renamed,
                Some('C') => FileStatus::Copied,
                Some('T') => FileStatus::TypeChanged,
                _ => FileStatus::Modified,
            };
            let two = matches!(status, FileStatus::Renamed | FileStatus::Copied);
            let old_path = two.then(|| tokens.next()).flatten().map(PathBuf::from);
            let Some(path) = tokens.next().map(PathBuf::from) else {
                break;
            };
            files.push(ChangedFile {
                status,
                path,
                old_path,
                lines: None,
            });
        } else if let Some((added, rest)) = token.split_once('\t')
            && let Some((removed, path)) = rest.split_once('\t')
        {
            if path.is_empty() {
                tokens.next();
                tokens.next();
            }
            if let Some(file) = files.get_mut(counted) {
                file.lines = added.parse().ok().zip(removed.parse().ok());
            }
            counted += 1;
        }
    }
    files
}

/// A local or a remote branch, with its last commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    pub name: String,
    pub remote: bool,
    pub current: bool,
    pub commit: String,
    pub upstream: Option<String>,
    /// The upstream was deleted.
    pub gone: bool,
    pub ahead: u32,
    pub behind: u32,
    pub date: i64,
    pub author: String,
    pub subject: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagInfo {
    pub name: String,
    /// The commit, through an annotated tag.
    pub commit: String,
    pub date: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    pub commit: Option<String>,
    pub branch: Option<String>,
    pub bare: bool,
    pub locked: bool,
    /// Its folder is gone.
    pub prunable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contributor {
    pub name: String,
    pub email: String,
    pub commits: u32,
}

/// `git worktree list --porcelain`: the main one first.
pub fn parse_worktrees(text: &str) -> Vec<Worktree> {
    let mut out: Vec<Worktree> = Vec::new();
    for line in text.lines() {
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        if key == "worktree" {
            out.push(Worktree {
                path: PathBuf::from(value),
                ..Default::default()
            });
            continue;
        }
        let Some(w) = out.last_mut() else { continue };
        match key {
            "HEAD" => w.commit = Some(value.to_string()),
            "branch" => {
                let name = value.strip_prefix("refs/heads/").unwrap_or(value);
                w.branch = Some(name.to_string());
            }
            "bare" => w.bare = true,
            "locked" => w.locked = true,
            "prunable" => w.prunable = true,
            _ => {}
        }
    }
    out
}

/// One version of a file: the commit that made it, and the file's name there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileVersion {
    pub hash: String,
    pub path: PathBuf,
}

/// `log --follow --name-only -z --format=%x1e%H`: a record is `<hash> NUL? LF? <name> NUL`.
pub fn parse_file_versions(stdout: &[u8]) -> Vec<FileVersion> {
    let text = String::from_utf8_lossy(stdout);
    text.split('\u{1e}')
        .filter_map(|record| {
            let end = record.find(['\0', '\n'])?;
            let (hash, rest) = record.split_at(end);
            let name = rest.trim_start_matches(['\0', '\n']).split('\0').next()?;
            (!hash.is_empty() && !name.is_empty()).then(|| FileVersion {
                hash: hash.to_string(),
                path: PathBuf::from(name),
            })
        })
        .collect()
}

/// Not something git would read as an option.
pub(crate) fn plain(name: &str) -> Result<&str, ScmError> {
    if name.is_empty() || name.starts_with('-') {
        return Err(ScmError::Io(std::io::Error::other(format!(
            "'{name}' is not a valid name."
        ))));
    }
    Ok(name)
}

impl Repository {
    /// What `to` changed from `from`. With `since_split` it is what `to` did since the two
    /// parted (`from...to`), as a pull request shows it.
    pub fn files_between(
        &self,
        from: &str,
        to: &str,
        since_split: bool,
    ) -> Result<Vec<ChangedFile>, ScmError> {
        let base;
        let from = if since_split {
            let out = self.git(&["merge-base", plain(from)?, plain(to)?])?;
            base = String::from_utf8_lossy(&out).trim().to_string();
            base.as_str()
        } else {
            plain(from)?
        };
        let out = self.git(&[
            "diff",
            "--raw",
            "--numstat",
            "-z",
            "-M",
            "--no-ext-diff",
            from,
            plain(to)?,
            "--",
        ])?;
        Ok(parse_changed_files(&out))
    }

    /// The commit two refs parted at.
    pub fn merge_base(&self, a: &str, b: &str) -> Result<String, ScmError> {
        let out = self.git(&["merge-base", plain(a)?, plain(b)?])?;
        Ok(String::from_utf8_lossy(&out).trim().to_string())
    }

    /// `(only a has, only b has)`.
    pub fn ahead_behind(&self, a: &str, b: &str) -> Result<(u32, u32), ScmError> {
        let range = format!("{}...{}", plain(a)?, plain(b)?);
        let out = self.git(&["rev-list", "--left-right", "--count", &range, "--"])?;
        let text = String::from_utf8_lossy(&out);
        let mut n = text.split_whitespace().map(|n| n.parse().unwrap_or(0));
        Ok((n.next().unwrap_or(0), n.next().unwrap_or(0)))
    }

    /// Local branches, then remote ones, each most recently used first.
    pub fn branches(&self) -> Result<Vec<Branch>, ScmError> {
        let out = self.git(&[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname)%1f%(HEAD)%1f%(objectname)%1f%(upstream:short)%1f%(upstream:track)%1f%(committerdate:unix)%1f%(authorname)%1f%(symref)%1f%(subject)",
            "refs/heads",
            "refs/remotes",
        ])?;
        let text = String::from_utf8_lossy(&out);
        let mut all: Vec<Branch> = text
            .lines()
            .filter_map(|line| {
                let mut f = line.splitn(9, '\x1f');
                let full = f.next()?;
                let (remote, name) = match full.strip_prefix("refs/heads/") {
                    Some(name) => (false, name),
                    None => (true, full.strip_prefix("refs/remotes/")?),
                };
                let current = f.next()? == "*";
                let commit = f.next()?.to_string();
                let upstream = Some(f.next()?.to_string()).filter(|u| !u.is_empty());
                let track = f.next()?;
                let count = |word: &str| {
                    let rest = track.split_once(word)?.1;
                    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
                    digits.parse().ok()
                };
                let date = f.next()?.parse().unwrap_or(0);
                let author = f.next()?.to_string();
                // `origin/HEAD` is another name of a branch.
                if !f.next()?.is_empty() {
                    return None;
                }
                Some(Branch {
                    name: name.to_string(),
                    remote,
                    current,
                    commit,
                    upstream,
                    gone: track == "[gone]",
                    ahead: count("ahead ").unwrap_or(0),
                    behind: count("behind ").unwrap_or(0),
                    date,
                    author,
                    subject: f.next()?.to_string(),
                })
            })
            .collect();
        all.sort_by_key(|b| (b.remote, !b.current));
        Ok(all)
    }

    /// Some remote branch has the commit.
    pub fn is_pushed(&self, commit: &str) -> Result<bool, ScmError> {
        let has = format!("--contains={}", plain(commit)?);
        let out = self.git(&["for-each-ref", "--count=1", &has, "refs/remotes"])?;
        Ok(!out.is_empty())
    }

    /// The versions of `path` (relative to the root) up to the commit `at`, newest first,
    /// each with the name the file had.
    pub fn file_versions(
        &self,
        at: &str,
        path: &std::path::Path,
    ) -> Result<Vec<FileVersion>, ScmError> {
        let path = path.to_string_lossy();
        let out = self.git(&[
            "log",
            "--follow",
            "--no-merges",
            "--name-only",
            "-z",
            "--format=%x1e%H",
            plain(at)?,
            "--",
            &path,
        ])?;
        Ok(parse_file_versions(&out))
    }

    /// Tags, newest first.
    pub fn tag_infos(&self) -> Result<Vec<TagInfo>, ScmError> {
        let out = self.git(&[
            "for-each-ref",
            "--sort=-creatordate",
            "--format=%(refname:strip=2)%1f%(objectname)%1f%(*objectname)%1f%(creatordate:unix)",
            "refs/tags",
        ])?;
        let text = String::from_utf8_lossy(&out);
        Ok(text
            .lines()
            .filter_map(|line| {
                let mut f = line.splitn(4, '\x1f');
                let name = f.next()?.to_string();
                let (object, peeled) = (f.next()?, f.next()?);
                let commit = if peeled.is_empty() { object } else { peeled };
                Some(TagInfo {
                    name,
                    commit: commit.to_string(),
                    date: f.next()?.parse().unwrap_or(0),
                })
            })
            .collect())
    }

    pub fn worktree_list(&self) -> Result<Vec<Worktree>, ScmError> {
        let out = self.git(&["worktree", "list", "--porcelain"])?;
        Ok(parse_worktrees(&String::from_utf8_lossy(&out)))
    }

    /// A worktree at `path`: on the new branch `new_branch` from `at`, or on the branch `at`.
    pub fn worktree_add(
        &self,
        path: &std::path::Path,
        new_branch: Option<&str>,
        at: &str,
    ) -> Result<(), ScmError> {
        let path = path.to_string_lossy();
        let mut args = vec!["worktree", "add"];
        if let Some(name) = new_branch {
            args.extend(["-b", plain(name)?]);
        }
        args.extend([plain(&path)?, plain(at)?]);
        self.run(&args, None, crate::git::COMMIT_TIMEOUT)
            .map(|_| ())
    }

    /// Git refuses a worktree with changes unless `force`.
    pub fn worktree_remove(&self, path: &std::path::Path, force: bool) -> Result<(), ScmError> {
        let path = path.to_string_lossy();
        let mut args = vec!["worktree", "remove"];
        if force {
            args.push("--force");
        }
        args.push(plain(&path)?);
        self.git(&args).map(|_| ())
    }

    /// Who wrote what HEAD has, most commits first.
    pub fn contributors(&self) -> Result<Vec<Contributor>, ScmError> {
        let out = self.run(
            &["shortlog", "-s", "-n", "-e", "--no-merges", "HEAD", "--"],
            None,
            GIT_TIMEOUT,
        )?;
        let text = String::from_utf8_lossy(&out);
        Ok(text
            .lines()
            .filter_map(|line| {
                let (n, who) = line.trim().split_once('\t')?;
                let (name, email) = who.rsplit_once(" <")?;
                Some(Contributor {
                    name: name.to_string(),
                    email: email.trim_end_matches('>').to_string(),
                    commits: n.trim().parse().ok()?,
                })
            })
            .collect())
    }
}
