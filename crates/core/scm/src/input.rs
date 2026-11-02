//! What the Source Control input is filled with from the repository: the git extension's
//! `getInputTemplate` (after a commit), `stripCommitMessageComments`, and `getRebaseCommit`
//! (the stopped rebase's commit, whose message the input shows).
use crate::git::Repository;
use std::path::{Path, PathBuf};

/// The commit a stopped rebase is at (VS Code `rebaseCommit`): its hash and message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RebaseCommit {
    pub hash: String,
    pub message: String,
}

/// JS line terminators: where `^` and `$` match with the `m` flag, and what `.` stops at.
fn is_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// `stripCommitMessageComments`: `text.replace(/^\s*#.*$\n?/gm, "").trim()`. As in JS, `\s*`
/// runs over line breaks, so blank lines before a comment go with it.
pub fn strip_commit_message_comments(text: &str) -> String {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut copied = 0;
    while i < chars.len() {
        let line_start = i == 0 || is_terminator(chars[i - 1].1);
        if line_start {
            let mut j = i;
            while j < chars.len() && chars[j].1.is_whitespace() {
                j += 1;
            }
            if j < chars.len() && chars[j].1 == '#' {
                // `.*` to the line's end, then one `\n`.
                while j < chars.len() && !is_terminator(chars[j].1) {
                    j += 1;
                }
                if j < chars.len() && chars[j].1 == '\n' {
                    j += 1;
                }
                out.push_str(&text[copied..chars[i].0]);
                copied = chars.get(j).map_or(text.len(), |c| c.0);
                // An empty match never happens here (`#` is consumed), so the scan goes on
                // from the match's end.
                i = j;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&text[copied..]);
    out.trim().to_string()
}

/// `getCommitTemplate`'s path: `~/` and `~user/` expanded against `home`, and a relative path
/// taken from `root`.
pub fn commit_template_path(configured: &str, home: &Path, root: &Path) -> PathBuf {
    let configured = configured.trim();
    let expanded = match configured.strip_prefix('~') {
        Some(rest) => match rest.find('/') {
            Some(slash) => {
                let user = &rest[..slash];
                let base = if user.is_empty() {
                    home.to_path_buf()
                } else {
                    home.parent().unwrap_or(home).join(user)
                };
                format!("{}/{}", base.display(), &rest[slash + 1..])
            }
            None => configured.to_string(),
        },
        None => configured.to_string(),
    };
    let path = PathBuf::from(expanded);
    if path.is_absolute() {
        path
    } else {
        root.join(path)
    }
}

impl Repository {
    /// `.git/<name>` under the working tree (the extension joins it to the root), its comment
    /// lines stripped; `None` when it cannot be read.
    fn dot_git_message(&self, name: &str) -> Option<String> {
        let text = std::fs::read_to_string(self.root().join(".git").join(name)).ok()?;
        Some(strip_commit_message_comments(&text))
    }

    /// `getCommitTemplate`: the file `git config --get commit.template` names, comment lines
    /// stripped; "" when none is set or it cannot be read.
    pub fn commit_template(&self) -> String {
        let Ok(out) = self.git(&["config", "--get", "commit.template"]) else {
            return String::new();
        };
        let configured = String::from_utf8_lossy(&out).to_string();
        if configured.is_empty() {
            return String::new();
        }
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        let path = commit_template_path(&configured, &home, self.root());
        std::fs::read_to_string(path)
            .map(|t| strip_commit_message_comments(&t))
            .unwrap_or_default()
    }

    /// `getInputTemplate`: `.git/MERGE_MSG`, else `.git/SQUASH_MSG` (the first that is not
    /// empty: `[merge, squash].find(t => !!t)`), else the commit template.
    pub fn input_template(&self) -> String {
        [
            self.dot_git_message("MERGE_MSG"),
            self.dot_git_message("SQUASH_MSG"),
        ]
        .into_iter()
        .flatten()
        .find(|m| !m.is_empty())
        .unwrap_or_else(|| self.commit_template())
    }

    /// `getRebaseCommit`: with `REBASE_HEAD` and `rebase-apply` or `rebase-merge` in the git
    /// folder, the commit `REBASE_HEAD` names (its message as `%B`, one trailing line break
    /// taken off, as `parseGitCommits` does).
    pub(crate) fn rebase_commit(&self) -> Option<RebaseCommit> {
        let dir = self.git_dir();
        if !dir.join("rebase-apply").exists() && !dir.join("rebase-merge").exists() {
            return None;
        }
        let hash = std::fs::read_to_string(dir.join("REBASE_HEAD")).ok()?;
        let hash = hash.trim().to_string();
        let out = self
            .git(&["show", "-s", "--format=%B%x00", &hash, "--"])
            .ok()?;
        let text = String::from_utf8_lossy(&out);
        let message = text.split('\0').next().unwrap_or_default();
        let message = message.strip_suffix('\n').unwrap_or(message).to_string();
        Some(RebaseCommit { hash, message })
    }
}
