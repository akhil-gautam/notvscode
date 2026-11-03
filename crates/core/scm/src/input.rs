//! What the Source Control input is filled with from the repository: the git extension's
//! `getInputTemplate` (after a commit), `stripCommitMessageComments`, and `getRebaseCommit`
//! (the stopped rebase's commit, whose message the input shows).
use crate::git::Repository;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
};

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

/// The last `getInputTemplate` answer of a repository and what it was read from, so a status
/// update reads it again (two files and a `git config`) only when one of those changed.
#[derive(Clone, Debug, Default)]
pub struct TemplateCache {
    stamps: Option<TemplateStamps>,
    template_file: Option<PathBuf>,
    template: String,
}

/// The system config file git reads, as git itself names it (`git var GIT_CONFIG_SYSTEM`:
/// git's own prefix, with `GIT_CONFIG_SYSTEM` and `GIT_CONFIG_NOSYSTEM` applied), asked
/// once. The caller keeps one per repository open and hands it to every template read;
/// clones share the answer, so a read replaced before it lands does not ask again. A
/// failure means no system stamp until the repository is opened again (a new value).
#[derive(Clone, Debug, Default)]
pub struct SystemConfig(Arc<SystemConfigInner>);

#[derive(Debug, Default)]
struct SystemConfigInner {
    answer: OnceLock<Option<PathBuf>>,
    lookups: AtomicUsize,
}

impl SystemConfig {
    /// The file, asked for at the first call (on the caller's thread: a background one).
    fn path(&self, repo: &Repository) -> Option<PathBuf> {
        self.0
            .answer
            .get_or_init(|| {
                self.0.lookups.fetch_add(1, Ordering::Relaxed);
                repo.system_config_file()
            })
            .clone()
    }

    /// How many times git was asked (for tests: once per value).
    #[doc(hidden)]
    pub fn lookups_for_test(&self) -> usize {
        self.0.lookups.load(Ordering::Relaxed)
    }
}

impl TemplateCache {
    /// The template as last read ("" before the first read).
    pub fn template(&self) -> &str {
        &self.template
    }
}

/// The modification times (`None`: missing) of the files the template depends on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct TemplateStamps(Vec<(PathBuf, Option<std::time::SystemTime>)>);

impl TemplateStamps {
    fn of<'a>(files: impl Iterator<Item = &'a PathBuf>) -> TemplateStamps {
        TemplateStamps(
            files
                .map(|f| {
                    (
                        f.clone(),
                        std::fs::metadata(f).and_then(|m| m.modified()).ok(),
                    )
                })
                .collect(),
        )
    }
}

impl Repository {
    /// [`Repository::input_template`], read again only when a file it depends on changed
    /// since `cache` was filled: true when it was read (and `git config` ran). `system` is
    /// the repository open's [`SystemConfig`].
    pub fn input_template_cached(&self, cache: &mut TemplateCache, system: &SystemConfig) -> bool {
        self.input_template_cached_inner(cache, system, &mut || {})
    }

    /// [`Self::input_template_cached`] with `during` run after the merge and squash messages
    /// were read and before `git config` (for a test: a file written while a read runs).
    #[doc(hidden)]
    pub fn input_template_cached_for_test(
        &self,
        cache: &mut TemplateCache,
        system: &SystemConfig,
        mut during: impl FnMut(),
    ) -> bool {
        self.input_template_cached_inner(cache, system, &mut during)
    }

    fn input_template_cached_inner(
        &self,
        cache: &mut TemplateCache,
        system: &SystemConfig,
        during: &mut dyn FnMut(),
    ) -> bool {
        // Every stamp is taken before the file it stamps is read, so a change while reading is
        // seen at the next call.
        let fixed = TemplateStamps::of(self.template_inputs(system).iter());
        let with_file = |file: Option<&PathBuf>| {
            let mut stamps = fixed.clone();
            stamps.0.extend(TemplateStamps::of(file.into_iter()).0);
            stamps
        };
        let stamps = with_file(cache.template_file.as_ref());
        if cache.stamps.as_ref() == Some(&stamps) {
            return false;
        }
        // As `input_template`.
        let message = [
            self.dot_git_message("MERGE_MSG"),
            self.dot_git_message("SQUASH_MSG"),
        ]
        .into_iter()
        .flatten()
        .find(|m| !m.is_empty());
        cache.stamps = Some(match message {
            Some(m) => {
                cache.template = m;
                stamps
            }
            None => {
                during();
                let file = self.commit_template_file();
                // Another template file: only it is stamped now (before it is read); the
                // others keep the stamps taken before the merge and squash messages were read.
                let stamps = if file == cache.template_file {
                    stamps
                } else {
                    with_file(file.as_ref())
                };
                cache.template = file
                    .as_deref()
                    .and_then(|p| std::fs::read_to_string(p).ok())
                    .map(|t| strip_commit_message_comments(&t))
                    .unwrap_or_default();
                cache.template_file = file;
                stamps
            }
        });
        true
    }

    /// The files the template comes from besides the template file itself: the merge and
    /// squash messages and the config files `commit.template` is read from (the repository's
    /// in the common dir, a worktree's `config.worktree`, the global one as git finds it from
    /// the environment, and the system one as git names it, once per `system`). Files a config
    /// includes are not followed, nor the config Apple's git reads from its Xcode prefix
    /// (scope "unknown", which `git var` does not name).
    fn template_inputs(&self, system: &SystemConfig) -> Vec<PathBuf> {
        let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
        let home = env("HOME").map(PathBuf::from);
        let mut files = vec![
            self.root().join(".git").join("MERGE_MSG"),
            self.root().join(".git").join("SQUASH_MSG"),
            self.common_dir().join("config"),
            self.common_dir().join("config.worktree"),
        ];
        if self.git_dir() != self.common_dir() {
            files.push(self.git_dir().join("config.worktree"));
        }
        match env("GIT_CONFIG_GLOBAL") {
            Some(global) => files.push(PathBuf::from(global)),
            None => {
                let xdg = env("XDG_CONFIG_HOME")
                    .map(PathBuf::from)
                    .or_else(|| home.as_ref().map(|h| h.join(".config")));
                files.extend(xdg.map(|x| x.join("git").join("config")));
                files.extend(home.map(|h| h.join(".gitconfig")));
            }
        }
        files.extend(system.path(self));
        files
    }

    /// `git var GIT_CONFIG_SYSTEM`, not logged (VS Code never runs it, so Output > Git does
    /// not show it). Exit 1 with nothing printed is git's "none" (`GIT_CONFIG_NOSYSTEM`);
    /// exit 129 is an older git without the variable. Either way, and on any other failure,
    /// nothing is stamped.
    fn system_config_file(&self) -> Option<PathBuf> {
        match self.git_unlogged(&["var", "GIT_CONFIG_SYSTEM"]) {
            Ok(out) if out.status.success() => {
                Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
                    .filter(|p| !p.is_empty())
                    .map(PathBuf::from)
            }
            Ok(out) if matches!(out.status.code(), Some(1) | Some(129)) => None,
            failed => {
                tracing::warn!(
                    ?failed,
                    "`git var GIT_CONFIG_SYSTEM` failed: the system config is not watched for \
                     commit.template until the repository is opened again"
                );
                None
            }
        }
    }

    /// `.git/<name>` under the working tree (the extension joins it to the root), its comment
    /// lines stripped; `None` when it cannot be read.
    fn dot_git_message(&self, name: &str) -> Option<String> {
        let text = std::fs::read_to_string(self.root().join(".git").join(name)).ok()?;
        Some(strip_commit_message_comments(&text))
    }

    /// `getCommitTemplate`: the file `git config --get commit.template` names, comment lines
    /// stripped; "" when none is set or it cannot be read.
    pub fn commit_template(&self) -> String {
        self.commit_template_file()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map(|t| strip_commit_message_comments(&t))
            .unwrap_or_default()
    }

    /// The file `git config --get commit.template` names, if one is set.
    fn commit_template_file(&self) -> Option<PathBuf> {
        let out = self.git(&["config", "--get", "commit.template"]).ok()?;
        let configured = String::from_utf8_lossy(&out).to_string();
        if configured.trim().is_empty() {
            return None;
        }
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        Some(commit_template_path(&configured, &home, self.root()))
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
