//! Stash, merge, rebase, tags, undo, amend, cherry-pick and branch deletion and renaming: the
//! git extension's `Repository` methods of the same names (`extensions/git/dist/main.js`,
//! offsets 386973..397100 for the commands' arguments, 401740 `getStashes`, 650456
//! `undoCommit`). Every call goes through [`Repository::run`]'s one logged spawn.
//!
//! Deviation from the plan: `undo_last_commit` resets with `--soft`, as the bundle does
//! (`reset(e, t=false)` is `["reset", t ? "--hard" : "--soft", e]`): the undone commit's
//! changes stay staged.
use crate::{
    Progress, RefKind, Repository, ScmError,
    git::{COMMIT_TIMEOUT, GIT_TIMEOUT},
};
use regex::Regex;
use std::{ffi::OsStr, sync::LazyLock};

/// One `git stash list` record (the extension's `Stash`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stash {
    pub index: usize,
    pub hash: String,
    pub parents: Vec<String>,
    /// The branch the stash was made on.
    pub branch_name: String,
    /// `msg`, or `WIP (subject)` for a stash made without a message.
    pub description: String,
    pub author_time: i64,
    pub commit_time: i64,
}

/// What [`Repository::undo_last_commit`] undid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoOutcome {
    /// The undone commit's message, for the commit box.
    pub message: String,
    pub was_merge: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CherryPickOutcome {
    Applied,
    /// The pick left nothing to commit: it was aborted with `cherry-pick --abort`.
    Empty,
}

/// `%H%n%P%n%gd%n%gs%n%at%n%ct` (the extension's `Pk`).
const STASH_FORMAT: &str = "--format=%H%n%P%n%gd%n%gs%n%at%n%ct";

static STASH_SUBJECT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(WIP\s)?on\s([^:]+):\s(.*)$").expect("a fixed pattern"));
static STASH_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^stash@\{(\d+)\}$").expect("a fixed pattern"));
static EMPTY_PICK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"The previous cherry-pick is now empty, possibly due to conflict resolution\.")
        .expect("a fixed pattern")
});

/// The records of `git stash list -z`, one stash per record; one that does not parse is
/// skipped (the extension's regex does the same).
pub(crate) fn parse_stashes(out: &str) -> Vec<Stash> {
    out.split('\0')
        .filter_map(|record| {
            let mut lines = record.trim_start_matches('\n').lines();
            let hash = lines.next()?.trim();
            let parents = lines.next()?;
            let index = STASH_NAME.captures(lines.next()?)?[1].parse().ok()?;
            let subject = lines.next()?;
            let author_time = lines.next()?.trim().parse().ok()?;
            let commit_time = lines.next()?.trim().parse().ok()?;
            let caps = STASH_SUBJECT.captures(subject)?;
            let text = caps[3].trim();
            Some(Stash {
                index,
                hash: hash.to_string(),
                parents: parents.split(' ').map(str::to_string).collect(),
                branch_name: caps[2].trim().to_string(),
                description: if caps.get(1).is_some() {
                    format!("WIP ({text})")
                } else {
                    text.to_string()
                },
                author_time,
                commit_time,
            })
        })
        .collect()
}

/// The tags of `git ls-remote --tags` (`getRemoteRefs`' parser) as (name, object id): lines of
/// an object id, a tab and `refs/tags/<name>`; `^{}` is dropped and a name listed once.
pub(crate) fn parse_remote_tags(out: &str) -> Vec<(String, String)> {
    static LINE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^([0-9a-f]{40}|[0-9a-f]{64})\trefs/tags/([^ ]+)$").expect("a fixed pattern")
    });
    let mut seen = std::collections::HashSet::new();
    out.lines()
        .filter_map(|l| LINE.captures(l))
        .map(|c| (c[2].trim_end_matches("^{}").to_string(), c[1].to_string()))
        .filter(|(name, _)| seen.insert(name.clone()))
        .collect()
}

/// A revision typed or picked must not read as an option (`git <cmd> --exec=...`).
fn reference(name: &str) -> Result<&str, ScmError> {
    if name.is_empty() || name.starts_with('-') {
        return Err(ScmError::Io(std::io::Error::other(
            "Expected a commit reference",
        )));
    }
    Ok(name)
}

impl Repository {
    /// `git stash push [-u] [-S] [-m message]`.
    pub fn stash(
        &self,
        message: Option<&str>,
        include_untracked: bool,
        staged_only: bool,
    ) -> Result<(), ScmError> {
        let mut args = vec!["stash", "push"];
        if include_untracked {
            args.push("-u");
        }
        if staged_only {
            args.push("-S");
        }
        if let Some(message) = message.filter(|m| !m.is_empty()) {
            args.extend(["-m", message]);
        }
        self.stash_run(&args, GIT_TIMEOUT).map(|_| ())
    }

    /// The stashes, newest first.
    pub fn stash_list(&self) -> Result<Vec<Stash>, ScmError> {
        let out = self.git(&["stash", "list", STASH_FORMAT, "-z"])?;
        Ok(parse_stashes(&String::from_utf8_lossy(&out)))
    }

    /// `git stash pop [--index] [stash@{N}]`.
    pub fn stash_pop(&self, index: Option<usize>, reinstate_index: bool) -> Result<(), ScmError> {
        self.pop_or_apply("pop", index, reinstate_index)
    }

    /// `git stash apply [--index] [stash@{N}]`.
    pub fn stash_apply(&self, index: Option<usize>, reinstate_index: bool) -> Result<(), ScmError> {
        self.pop_or_apply("apply", index, reinstate_index)
    }

    fn pop_or_apply(
        &self,
        verb: &str,
        index: Option<usize>,
        reinstate_index: bool,
    ) -> Result<(), ScmError> {
        let at = index.map(|n| format!("stash@{{{n}}}"));
        let mut args = vec!["stash", verb];
        if reinstate_index {
            args.push("--index");
        }
        if let Some(at) = &at {
            args.push(at);
        }
        self.stash_run(&args, COMMIT_TIMEOUT).map(|_| ())
    }

    /// `git stash drop stash@{N}`.
    pub fn stash_drop(&self, index: usize) -> Result<(), ScmError> {
        let at = format!("stash@{{{index}}}");
        self.stash_run(&["stash", "drop", &at], GIT_TIMEOUT)
            .map(|_| ())
    }

    /// `git stash clear`.
    pub fn stash_drop_all(&self) -> Result<(), ScmError> {
        self.stash_run(&["stash", "clear"], GIT_TIMEOUT).map(|_| ())
    }

    /// Stash commands without `GIT_LITERAL_PATHSPECS`, which breaks git's cleanup of the
    /// untracked files a stash takes.
    fn stash_run(&self, args: &[&str], timeout: std::time::Duration) -> Result<Vec<u8>, ScmError> {
        self.run_env(args, &[("GIT_LITERAL_PATHSPECS", OsStr::new("0"))], timeout)
    }

    /// `git merge <reference>`.
    pub fn merge(&self, reference_name: &str) -> Result<(), ScmError> {
        self.run(&["merge", reference(reference_name)?], None, COMMIT_TIMEOUT)
            .map(|_| ())
    }

    pub fn merge_abort(&self) -> Result<(), ScmError> {
        self.git(&["merge", "--abort"]).map(|_| ())
    }

    /// `git rebase <onto>`.
    pub fn rebase(&self, onto: &str) -> Result<(), ScmError> {
        self.run(&["rebase", reference(onto)?], None, COMMIT_TIMEOUT)
            .map(|_| ())
    }

    pub fn rebase_abort(&self) -> Result<(), ScmError> {
        self.git(&["rebase", "--abort"]).map(|_| ())
    }

    /// `git rebase --continue` with `GIT_EDITOR=true`: no editor opens for the message.
    pub fn rebase_continue(&self) -> Result<(), ScmError> {
        self.run_env(
            &["rebase", "--continue"],
            &[("GIT_EDITOR", OsStr::new("true"))],
            COMMIT_TIMEOUT,
        )
        .map(|_| ())
    }

    /// `git tag [-a name -m message | name] [ref]`.
    pub fn create_tag(
        &self,
        name: &str,
        message: Option<&str>,
        reference_name: Option<&str>,
    ) -> Result<(), ScmError> {
        reference(name)?;
        let mut args = vec!["tag"];
        match message.filter(|m| !m.is_empty()) {
            Some(message) => args.extend(["-a", name, "-m", message]),
            None => args.push(name),
        }
        if let Some(r) = reference_name {
            args.push(reference(r)?);
        }
        self.git(&args).map(|_| ())
    }

    /// `git tag -d <name>`.
    pub fn delete_tag(&self, name: &str) -> Result<(), ScmError> {
        self.git(&["tag", "-d", reference(name)?]).map(|_| ())
    }

    /// The local tags, most recently committed first.
    pub fn tags(&self) -> Result<Vec<String>, ScmError> {
        Ok(self
            .refs()?
            .into_iter()
            .filter(|r| r.kind == RefKind::Tag)
            .map(|r| r.name)
            .collect())
    }

    /// The parents and message of `HEAD` (`show -s --format=%P%n%B -z`; the message loses
    /// one trailing newline, as the extension's parser does).
    fn last_commit(&self) -> Result<(Vec<String>, String), ScmError> {
        let out = self.git(&["show", "-s", "--format=%P%n%B", "-z", "HEAD", "--"])?;
        let text = String::from_utf8_lossy(&out);
        let text = text.trim_end_matches('\0');
        let (parents, message) = text.split_once('\n').unwrap_or((text, ""));
        let message = message.strip_suffix('\n').unwrap_or(message);
        Ok((
            parents.split_whitespace().map(str::to_string).collect(),
            message.to_string(),
        ))
    }

    /// Whether the last commit is a merge.
    pub fn is_last_commit_merge(&self) -> Result<bool, ScmError> {
        Ok(self.last_commit()?.0.len() > 1)
    }

    /// `git.undoCommit`: `reset --soft HEAD~`, or with a single commit `update-ref -d HEAD`
    /// and everything unstaged. The undone commit's message is returned for the commit box.
    pub fn undo_last_commit(&self) -> Result<UndoOutcome, ScmError> {
        if self.head()?.commit.is_none() {
            return Err(ScmError::Io(std::io::Error::other(
                "Can't undo because HEAD doesn't point to any commit.",
            )));
        }
        let (parents, message) = self.last_commit()?;
        if parents.is_empty() {
            self.git(&["update-ref", "-d", "HEAD"])?;
            self.git(&["rm", "--cached", "-r", "--", "."])?;
        } else {
            self.git(&["reset", "--soft", "HEAD~"])?;
        }
        Ok(UndoOutcome {
            message,
            was_merge: parents.len() > 1,
        })
    }

    /// `git commit --amend`: with `message` it replaces the message (stdin), without it
    /// `--no-edit` keeps it. `require_user_config` as for [`commit`](Self::commit).
    pub fn amend(
        &self,
        message: Option<&str>,
        signoff: bool,
        no_verify: bool,
        require_user_config: bool,
    ) -> Result<(), ScmError> {
        let mut args = vec!["commit", "--quiet"];
        if message.is_some() {
            args.extend(["--allow-empty-message", "--file", "-"]);
        }
        args.push("--amend");
        if message.is_none() {
            args.push("--no-edit");
        }
        args.push("--allow-empty-message");
        if signoff {
            args.push("--signoff");
        }
        if no_verify {
            args.push("--no-verify");
        }
        self.git_commit(&args, message.unwrap_or("").as_bytes(), require_user_config)
            .map(|_| ())
    }

    /// `git cherry-pick <hash>`. A pick that leaves nothing is aborted and is `Empty`; any
    /// other failure is the error, with code `CherryPickConflict`.
    pub fn cherry_pick(&self, hash: &str) -> Result<CherryPickOutcome, ScmError> {
        match self.run(&["cherry-pick", reference(hash)?], None, COMMIT_TIMEOUT) {
            Ok(_) => Ok(CherryPickOutcome::Applied),
            Err(ScmError::Git { stderr, .. }) if EMPTY_PICK.is_match(&stderr) => {
                self.cherry_pick_abort()?;
                Ok(CherryPickOutcome::Empty)
            }
            Err(e) => Err(e),
        }
    }

    pub fn cherry_pick_abort(&self) -> Result<(), ScmError> {
        self.git(&["cherry-pick", "--abort"]).map(|_| ())
    }

    /// `git branch -d|-D <name>`.
    pub fn delete_branch(&self, name: &str, force: bool) -> Result<(), ScmError> {
        self.git(&["branch", if force { "-D" } else { "-d" }, reference(name)?])
            .map(|_| ())
    }

    /// `git branch -m <new name>`: renames the current branch.
    pub fn rename_branch(&self, new_name: &str) -> Result<(), ScmError> {
        self.git(&["branch", "-m", reference(new_name)?])
            .map(|_| ())
    }

    /// `git push <remote> --delete <name>`.
    pub fn delete_remote_branch(
        &self,
        remote: &str,
        name: &str,
        p: &mut Progress,
    ) -> Result<(), ScmError> {
        let args = ["push", remote, "--delete", name].map(String::from);
        self.run_remote(&args, p).map(|_| ())
    }

    /// `git push <remote> --delete <name>`: the extension's `deleteRemoteRef` for a tag too,
    /// with the tag's bare name (git refuses a name that is also a branch there).
    pub fn delete_remote_tag(
        &self,
        remote: &str,
        name: &str,
        p: &mut Progress,
    ) -> Result<(), ScmError> {
        self.delete_remote_branch(remote, name, p)
    }

    /// `git ls-remote --tags <remote>`: the remote's tag names (an annotated tag's peeled
    /// `^{}` line is not a second tag), each once.
    pub fn remote_tags(
        &self,
        remote: &str,
        p: &mut Progress,
    ) -> Result<Vec<(String, String)>, ScmError> {
        let args = ["ls-remote", "--tags", remote].map(String::from);
        let out = self.run_remote(&args, p)?;
        Ok(parse_remote_tags(&String::from_utf8_lossy(&out)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stash_records_parse_with_and_without_wip() {
        let out = "aaaa\nbbbb cccc\nstash@{0}\nOn main: my note\n100\n200\0\
                   dddd\neeee\nstash@{1}\nWIP on dev: 1234567 subject here\n300\n400\0";
        let stashes = parse_stashes(out);
        assert_eq!(stashes.len(), 2);
        assert_eq!(stashes[0].index, 0);
        assert_eq!(stashes[0].parents, ["bbbb", "cccc"]);
        assert_eq!(stashes[0].branch_name, "main");
        assert_eq!(stashes[0].description, "my note");
        assert_eq!((stashes[0].author_time, stashes[0].commit_time), (100, 200));
        assert_eq!(stashes[1].index, 1);
        assert_eq!(stashes[1].branch_name, "dev");
        assert_eq!(stashes[1].description, "WIP (1234567 subject here)");
    }

    #[test]
    fn remote_tags_lose_the_peeled_lines_and_repeats() {
        let h = "a".repeat(40);
        let out = format!(
            "{h}\trefs/tags/v1\n{h}\trefs/tags/v1^{{}}\n{h}\trefs/tags/v2\n{h}\trefs/heads/x\n"
        );
        assert_eq!(
            parse_remote_tags(&out),
            [("v1".to_string(), h.clone()), ("v2".to_string(), h)]
        );
    }

    #[test]
    fn a_record_that_does_not_parse_is_skipped() {
        assert!(parse_stashes("junk\0").is_empty());
        assert!(parse_stashes("").is_empty());
    }

    #[test]
    fn a_revision_that_reads_as_an_option_is_refused() {
        assert!(reference("--exec=x").is_err());
        assert!(reference("").is_err());
        assert_eq!(reference("main").unwrap(), "main");
    }
}
