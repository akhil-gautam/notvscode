//! Walking a file's versions one by one, and links to lines on the repository's host.
use crate::{
    diff_editor::{Change, Side},
    documents::Document,
    workbench::Workbench,
};
use gpui::{ClipboardItem, Context, Window};
use nv_scm::{ScmError, inspect::FileVersion, web::WebRepo};
use nv_workspace::OpenMode;
use std::path::PathBuf;

/// The commit whose change to a file the tab shows, and the file.
pub(crate) fn revision_of(doc: &Document) -> Option<(PathBuf, String)> {
    let change = &doc.diff.as_ref()?.change;
    match (&change.original, &change.modified) {
        (Some(Side::Commit(_)), Side::Commit(rev)) => Some((change.file.clone(), rev.clone())),
        _ => None,
    }
}

/// Where a step goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// The change this version made; the older version, if there is one.
    Change(FileVersion, Option<FileVersion>),
    /// Newer than the last commit: the file itself.
    File(PathBuf),
    None,
}

/// The step from `now` (the file as it is when `None`) through `versions`, newest first.
pub fn step(versions: &[FileVersion], now: Option<&str>, older: bool) -> Step {
    let at = now.and_then(|now| versions.iter().position(|v| v.hash == now));
    let to = match (now, at, older) {
        (None, _, true) => 0,
        (None, _, false) => return Step::None,
        (Some(_), Some(at), true) => at + 1,
        (Some(_), Some(0), false) => {
            return Step::File(versions[0].path.clone());
        }
        (Some(_), Some(at), false) => at - 1,
        (Some(_), None, _) => return Step::None,
    };
    match versions.get(to) {
        Some(v) => Step::Change(v.clone(), versions.get(to + 1).cloned()),
        None => Step::None,
    }
}

fn short(hash: &str) -> &str {
    hash.get(..7).unwrap_or(hash)
}

impl Workbench {
    pub(crate) fn git_step(&mut self, older: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.scm.repository().map(|r| r.root().to_path_buf()) else {
            return;
        };
        let Some(doc) = self.active_document() else {
            self.notify_info("Open a file to walk through its revisions.", cx);
            return;
        };
        let (path, now) = match (revision_of(doc), &doc.path) {
            (Some((path, rev)), _) => (path, Some(rev)),
            (None, Some(path)) if doc.diff.is_none() => (path.clone(), None),
            _ => return,
        };
        let Ok(relative) = path.strip_prefix(&root).map(PathBuf::from) else {
            return;
        };
        self.run_git_read(
            move |repo| {
                let mut versions = repo.file_versions("HEAD", &relative)?;
                let known = |v: &[FileVersion]| now.iter().all(|n| v.iter().any(|v| v.hash == *n));
                if !known(&versions) {
                    // The name is one the file had: go by the one it has now.
                    for head in
                        repo.files_between(now.as_deref().unwrap_or("HEAD"), "HEAD", false)?
                    {
                        if head.old_path.as_deref() == Some(relative.as_path()) {
                            versions = repo.file_versions("HEAD", &head.path)?;
                        }
                    }
                }
                if let Some(rev) = now.as_ref().filter(|_| !known(&versions)) {
                    // A commit of another branch, or a merge: from itself back.
                    versions = repo.file_versions(rev, &relative)?;
                    if !known(&versions) {
                        let path = relative.clone();
                        let hash = rev.clone();
                        versions.insert(0, FileVersion { hash, path });
                    }
                }
                let step = step(&versions, now.as_deref(), older);
                let empty = match &step {
                    Step::Change(_, None) => repo.empty_tree()?,
                    _ => String::new(),
                };
                Ok((step, empty))
            },
            move |wb, result, window, cx| match result {
                Ok((Step::Change(new, old), empty)) => {
                    let name = new
                        .path
                        .file_name()
                        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                    let title = match &old {
                        Some(o) => format!("{name} ({} ↔ {})", short(&o.hash), short(&new.hash)),
                        None => format!("{name} ({}, added)", short(&new.hash)),
                    };
                    let before = old.as_ref().unwrap_or(&new).path.clone();
                    let change = Change {
                        title,
                        file: root.join(&new.path),
                        head_path: root.join(before),
                        original: Some(Side::Commit(old.map_or(empty, |o| o.hash))),
                        modified: Side::Commit(new.hash),
                    };
                    wb.open_change(change, OpenMode::Preview, window, cx);
                }
                Ok((Step::File(path), _)) => wb.open_path(root.join(path), window, cx),
                Ok((Step::None, _)) => {
                    let end = if older { "older" } else { "newer" };
                    wb.notify_info(format!("There is no {end} revision of this file."), cx);
                }
                Err(err) => wb.present_git_error(err, window, cx),
            },
            window,
            cx,
        );
    }

    /// The selected lines on the host, copied or opened. The link names a commit, so it keeps
    /// showing these lines; one the host does not have yet is replaced by the last it has.
    pub(crate) fn git_line_link(
        &mut self,
        open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((path, lines)) = crate::git_tab::active_file(self, cx) else {
            return;
        };
        self.run_git_read(
            move |repo| {
                let remotes = repo.remotes()?;
                let remote = remotes
                    .iter()
                    .find(|r| r.name == "origin")
                    .or(remotes.first());
                let web = remote
                    .and_then(|r| r.fetch_url.as_deref().or(r.push_url.as_deref()))
                    .and_then(WebRepo::of);
                let Some(web) = web else {
                    return Err(ScmError::Io(std::io::Error::other(
                        "This repository has no remote on GitHub, GitLab, Bitbucket, Azure DevOps or Gitea.",
                    )));
                };
                let head = repo.point()?;
                let mut commit = head.commit.clone();
                let mut pushed = repo.is_pushed(&commit)?;
                if !pushed {
                    let branches = repo.branches()?;
                    let upstream = branches
                        .iter()
                        .find(|b| b.current)
                        .and_then(|b| b.upstream.clone().filter(|_| !b.gone));
                    if let Some(upstream) = upstream {
                        commit = repo.merge_base("HEAD", &upstream)?;
                        pushed = true;
                    }
                }
                Ok((web.file(&path.to_string_lossy(), &commit, Some(lines)), pushed))
            },
            move |wb, result, window, cx| match result {
                Ok((url, pushed)) => {
                    if open {
                        cx.open_url(&url);
                    } else {
                        cx.write_to_clipboard(ClipboardItem::new_string(url));
                    }
                    if !pushed {
                        wb.notify_info(
                            "This commit is not pushed yet: the link works once it is.",
                            cx,
                        );
                    }
                }
                Err(ScmError::Io(err)) => {
                    wb.notify_info(err.to_string(), cx);
                }
                Err(err) => wb.present_git_error(err, window, cx),
            },
            window,
            cx,
        );
    }
}

pub(crate) fn register_step_commands(reg: &mut nv_command::Registry<crate::globals::AppHandler>) {
    use crate::commands::register_on_workbench as register;
    let git = Some("Git");
    register(
        reg,
        "notvscode.git.previousRevision",
        "Open Previous Revision",
        git,
        |wb, w, cx| wb.git_step(true, w, cx),
    );
    register(
        reg,
        "notvscode.git.nextRevision",
        "Open Next Revision",
        git,
        |wb, w, cx| wb.git_step(false, w, cx),
    );
    register(
        reg,
        "notvscode.git.copyLink",
        "Copy Link to Selected Lines",
        git,
        |wb, w, cx| wb.git_line_link(false, w, cx),
    );
    register(
        reg,
        "notvscode.git.openLineOnHost",
        "Open Selected Lines on GitHub, GitLab or Bitbucket",
        git,
        |wb, w, cx| wb.git_line_link(true, w, cx),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_walk_the_versions_and_end_at_the_file() {
        let v = |hash: &str, path: &str| FileVersion {
            hash: hash.into(),
            path: path.into(),
        };
        let all = [v("c", "new"), v("b", "new"), v("a", "old")];
        let change = |i: usize| Step::Change(all[i].clone(), all.get(i + 1).cloned());
        assert_eq!(step(&all, None, true), change(0));
        assert_eq!(step(&all, Some("c"), true), change(1));
        assert_eq!(step(&all, Some("b"), true), change(2));
        assert_eq!(step(&all, Some("a"), true), Step::None);
        assert_eq!(step(&all, Some("a"), false), change(1));
        assert_eq!(step(&all, Some("c"), false), Step::File("new".into()));
        assert_eq!(step(&all, None, false), Step::None);
        assert_eq!(step(&all, Some("x"), true), Step::None);
        assert_eq!(step(&[], None, true), Step::None);
    }
}
