//! What the Git tab's menus and buttons do. Everything that moves a branch notes where it was
//! first, and can be undone from the toolbar.
use super::{
    Ask, GitTab, Pick, SideRow, Undo,
    ai::{AiJob, SPLIT},
    plan::Plan,
    short,
};
use crate::context_menus::{MenuTarget, Restore, pointer_anchor};
use gpui::{ClipboardItem, Context, Pixels, Point as At, Window};
use nv_scm::{
    CherryPickOutcome, Repository, ScmError,
    graph::{GraphCommit, LabelKind, Scope},
    rewrite::ResetMode,
};
use nv_widgets::context_menu::Entry;
use std::path::PathBuf;

/// Before the number of an entry of [`GitTab::menu_acts`], in a menu row's id.
const MENU_ID: &str = "git-tab:";
/// Between a submenu's name and a row of it.
const SUBMENU: char = '\u{1f}';

pub(crate) fn parse_menu_id(id: &str) -> Option<usize> {
    id.strip_prefix(MENU_ID)?.parse().ok()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Checkout(String),
    CheckoutRemote(String),
    CheckoutCommit(String),
    NewBranch(String),
    NewTag(String),
    NewWorktree(String),
    CherryPick(String),
    Revert(String, bool),
    Reset(String, ResetMode),
    /// Plan a rebase of what HEAD has after this commit (all of it without one).
    PlanRebase(Option<String>),
    RebaseOnto(String),
    Merge(String),
    Compare(String, String),
    Only(String),
    DeleteBranch(String),
    DeleteRemoteBranch(String),
    DeleteTag(String),
    StashApply(usize),
    StashPop(usize),
    StashDrop(usize),
    OpenWorktree(PathBuf),
    RemoveWorktree(PathBuf),
    /// Copies the second; the first says what it is.
    Copy(&'static str, String),
    OpenUrl(String),
    FileHistory(PathBuf),
    OpenFile(PathBuf),
    /// A file as it is in a commit, beside the file as it is now.
    CompareNow(String, PathBuf),
    RestoreFile(String, PathBuf),
    CopyPatch(String),
    RenameBranch(String),
    /// Ask an AI agent about something, which is selected first.
    Ai(AiJob, Pick),
    /// Any command of the app.
    Run(&'static str),
}

/// What went wrong, in git's words.
pub(super) fn reason(err: &ScmError) -> String {
    let text = match err {
        ScmError::Git { stderr, .. } if !stderr.trim().is_empty() => stderr.trim().to_string(),
        e => e.to_string(),
    };
    let line = text.lines().find(|l| !l.starts_with("hint:"));
    let line = line.unwrap_or(&text);
    line.trim_start_matches("fatal: ")
        .trim_start_matches("error: ")
        .to_string()
}

impl GitTab {
    /// Runs `op`; with `undo` the toolbar offers the way back to where the branch was.
    pub(super) fn operate(
        &mut self,
        label: String,
        undo: Option<&str>,
        op: impl FnOnce(&Repository) -> Result<Option<String>, ScmError> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(label);
        self.error = None;
        cx.notify();
        let undo = undo.map(String::from);
        let tab = cx.entity().downgrade();
        self.on_workbench(window, cx, move |wb, window, cx| {
            let ran = tab.clone();
            if !wb.git_allowed() || wb.scm.repository().is_none() {
                tab.update(cx, |tab, _| tab.busy = None).ok();
                return;
            }
            wb.run_git_result(
                Some(crate::scm_sync::LocalOp::History),
                move |repo| {
                    let before = repo.point().ok();
                    let result = op(repo);
                    Ok((before, repo.point().ok(), result))
                },
                move |wb, result, window, cx| {
                    let (before, after, result) = match result {
                        Ok(all) => all,
                        Err(e) => (None, None, Err(e)),
                    };
                    let note = result.as_ref().ok().cloned().flatten();
                    let why = result.as_ref().err().map(reason);
                    window.defer(cx, move |window, cx| {
                        ran.update(cx, |tab, cx| {
                            tab.busy = None;
                            if let (Some(label), Some(point), Some(after)) = (undo, before, after)
                                && point != after
                                && point.branch == after.branch
                            {
                                tab.undo = Some(Undo {
                                    label,
                                    point,
                                    after,
                                });
                            }
                            tab.error = why;
                            tab.reload(false, window, cx);
                            cx.notify();
                        })
                        .ok();
                    });
                    if let Some(note) = note {
                        wb.notify_info(note, cx);
                    }
                },
                window,
                cx,
            )
        });
    }

    /// Takes the last operation back, unless the branch moved on since.
    pub fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(undo) = self.undo.take() else { return };
        self.operate(
            format!("Undoing {}", undo.label),
            None,
            move |repo| {
                if repo.point()? != undo.after {
                    return Err(ScmError::Io(std::io::Error::other(
                        "The branch has moved since, so this can no longer be undone here.",
                    )));
                }
                if undo.label == SPLIT {
                    repo.uncommit(&undo.point.commit)?;
                } else {
                    repo.go_back(&undo.point)?;
                }
                Ok(None)
            },
            window,
            cx,
        );
    }

    pub(super) fn ask(
        &mut self,
        title: String,
        button: &'static str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut GitTab, String, &mut Window, &mut Context<GitTab>) + 'static,
    ) {
        self.ask = Some(Ask {
            title,
            button,
            then: Box::new(then),
        });
        self.answer.update(cx, |input, cx| {
            input.set_text(text.to_string(), cx);
            input.select_all(cx);
        });
        window.focus(&gpui::Focusable::focus_handle(self.answer.read(cx), cx), cx);
        cx.notify();
    }

    pub fn answer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.answer.read(cx).text().trim().to_string();
        if text.is_empty() {
            return;
        }
        if let Some(ask) = self.ask.take() {
            window.focus(&self.focus.clone(), cx);
            (ask.then)(self, text, window, cx);
        }
    }

    /// Asks in a dialog first, then runs `op`.
    fn confirm(
        &mut self,
        question: String,
        button: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut GitTab, &mut Window, &mut Context<GitTab>) + 'static,
    ) {
        let tab = cx.entity().downgrade();
        self.on_workbench(window, cx, move |wb, window, cx| {
            wb.confirm(&question, button, window, cx, move |_, window, cx| {
                tab.update(cx, |tab, cx| then(tab, window, cx)).ok();
            })
        });
    }

    pub fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::Checkout(name) => self.operate(
                format!("Checking out {name}"),
                None,
                move |r| r.checkout(&name).map(|_| None),
                window,
                cx,
            ),
            Act::CheckoutRemote(name) => self.operate(
                format!("Checking out {name}"),
                None,
                move |r| {
                    match r.tracking_branches(&name)?.first() {
                        Some(local) => r.checkout(local)?,
                        None => r.checkout_tracking(&name)?,
                    }
                    Ok(None)
                },
                window,
                cx,
            ),
            Act::CheckoutCommit(hash) => self.operate(
                format!("Checking out {}", short(&hash)),
                None,
                move |r| r.checkout_detached(&hash).map(|_| None),
                window,
                cx,
            ),
            Act::NewBranch(at) => self.ask(
                format!("New branch at {}", short(&at)),
                "Create Branch",
                "",
                window,
                cx,
                move |tab, name, window, cx| {
                    let name = nv_scm::sanitize_branch_name(&name, "-");
                    tab.operate(
                        format!("Creating {name}"),
                        None,
                        move |r| r.create_branch(&name, Some(&at)).map(|_| None),
                        window,
                        cx,
                    )
                },
            ),
            Act::NewTag(at) => self.ask(
                format!("New tag at {}", short(&at)),
                "Create Tag",
                "",
                window,
                cx,
                move |tab, name, window, cx| {
                    let name = name.replace(' ', "-");
                    tab.operate(
                        format!("Creating {name}"),
                        None,
                        move |r| r.create_tag(&name, None, Some(&at)).map(|_| None),
                        window,
                        cx,
                    )
                },
            ),
            Act::NewWorktree(at) => self.ask(
                format!("New worktree from {}, on a new branch named", short(&at)),
                "Create Worktree",
                "",
                window,
                cx,
                move |tab, name, window, cx| {
                    let name = nv_scm::sanitize_branch_name(&name, "-");
                    let folder = tab
                        .root
                        .file_name()
                        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                    // Next to the repository, so that it is not one of its files.
                    let leaf = format!("{folder}.worktrees/{}", name.replace('/', "-"));
                    let path = tab.root.with_file_name("").join(leaf);
                    tab.operate(
                        format!("Creating worktree {name}"),
                        None,
                        move |r| {
                            r.worktree_add(&path, Some(&name), &at)?;
                            Ok(Some(format!("Created a worktree in {}", path.display())))
                        },
                        window,
                        cx,
                    )
                },
            ),
            Act::CherryPick(hash) => self.operate(
                format!("Cherry-picking {}", short(&hash)),
                Some("cherry-pick"),
                move |r| {
                    Ok(match r.cherry_pick(&hash)? {
                        CherryPickOutcome::Applied => None,
                        CherryPickOutcome::Empty => {
                            Some("The branch already has these changes.".into())
                        }
                    })
                },
                window,
                cx,
            ),
            Act::Revert(hash, merge) => self.operate(
                format!("Reverting {}", short(&hash)),
                Some("revert"),
                move |r| r.revert(&hash, merge).map(|_| None),
                window,
                cx,
            ),
            Act::Reset(hash, mode) => {
                let run = move |tab: &mut GitTab, window: &mut Window, cx: &mut Context<GitTab>| {
                    tab.operate(
                        format!("Resetting to {}", short(&hash)),
                        Some("reset"),
                        move |r| {
                            let stashed = r.reset(&hash, mode)?;
                            let note = "Your uncommitted changes were stashed first.";
                            Ok(stashed.then(|| note.to_string()))
                        },
                        window,
                        cx,
                    )
                };
                run(self, window, cx)
            }
            Act::PlanRebase(base) => self.start_plan(base, window, cx),
            Act::RebaseOnto(name) => self.operate(
                format!("Rebasing onto {name}"),
                Some("rebase"),
                move |r| r.rebase(&name).map(|_| None),
                window,
                cx,
            ),
            Act::Merge(name) => self.operate(
                format!("Merging {name}"),
                Some("merge"),
                move |r| r.merge(&name).map(|_| None),
                window,
                cx,
            ),
            Act::Compare(a, b) => self.pick(Pick::Compare(a, b), window, cx),
            Act::Only(name) => self.set_scope(Scope::Refs(vec![name]), window, cx),
            Act::DeleteBranch(name) => self.on_workbench(window, cx, move |wb, window, cx| {
                wb.delete_branch_named(name, window, cx)
            }),
            Act::DeleteRemoteBranch(name) => {
                let question = format!("Delete '{name}' on the remote? Others may be using it.");
                self.confirm(question, "Delete Branch", window, cx, move |tab, w, cx| {
                    tab.on_workbench(w, cx, move |wb, window, cx| {
                        wb.delete_remote_branch_named(name, window, cx)
                    })
                })
            }
            Act::DeleteTag(name) => {
                let question = format!("Delete the tag '{name}' in this repository?");
                self.confirm(question, "Delete Tag", window, cx, move |tab, w, cx| {
                    let label = format!("Deleting {name}");
                    tab.operate(
                        label,
                        None,
                        move |r| r.delete_tag(&name).map(|_| None),
                        w,
                        cx,
                    )
                })
            }
            Act::StashApply(ix) => self.operate(
                "Applying the stash".into(),
                None,
                move |r| r.stash_apply(Some(ix), false).map(|_| None),
                window,
                cx,
            ),
            Act::StashPop(ix) => self.operate(
                "Popping the stash".into(),
                None,
                move |r| r.stash_pop(Some(ix), false).map(|_| None),
                window,
                cx,
            ),
            Act::StashDrop(ix) => {
                let Some(stash) = self.refs.stashes.iter().find(|s| s.index == ix) else {
                    return;
                };
                let hash = stash.hash.clone();
                let question = format!("Delete the stash '{}'?", stash.description);
                self.confirm(question, "Delete Stash", window, cx, move |tab, w, cx| {
                    tab.operate(
                        "Deleting the stash".into(),
                        None,
                        move |r| {
                            // Another one may have taken its number while the question stood.
                            let now = r.stash_list()?.into_iter().find(|s| s.hash == hash);
                            match now {
                                Some(s) => r.stash_drop(s.index).map(|_| None),
                                None => Ok(None),
                            }
                        },
                        w,
                        cx,
                    )
                })
            }
            Act::OpenWorktree(path) => self.on_workbench(window, cx, move |wb, window, cx| {
                wb.open_folder_in_new_window(path, None, window, cx)
            }),
            Act::RemoveWorktree(path) => {
                let question = format!(
                    "Remove the worktree {}? Its folder is deleted. Git refuses when it has changes.",
                    path.display()
                );
                self.confirm(
                    question,
                    "Remove Worktree",
                    window,
                    cx,
                    move |tab, w, cx| {
                        tab.operate(
                            "Removing the worktree".into(),
                            None,
                            move |r| r.worktree_remove(&path, false).map(|_| None),
                            w,
                            cx,
                        )
                    },
                )
            }
            Act::Copy(_, text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            Act::OpenUrl(url) => cx.open_url(&url),
            Act::FileHistory(path) => self.show_file(Some((path, None)), window, cx),
            Act::OpenFile(path) => {
                let path = self.root.join(path);
                self.on_workbench(window, cx, move |wb, window, cx| {
                    wb.open_path(path, window, cx)
                })
            }
            Act::CompareNow(commit, path) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let change = crate::diff_editor::Change {
                    title: format!("{name} ({} ↔ Now)", short(&commit)),
                    file: self.root.join(&path),
                    head_path: self.root.join(&path),
                    original: Some(crate::diff_editor::Side::Commit(commit)),
                    modified: crate::diff_editor::Side::WorkingTree,
                };
                self.on_workbench(window, cx, move |wb, window, cx| {
                    wb.open_change(change, nv_workspace::OpenMode::Preview, window, cx)
                })
            }
            Act::RestoreFile(commit, path) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                self.operate(
                    format!("Restoring {name}"),
                    None,
                    move |r| {
                        let stashed = r.restore_file(&commit, &path)?;
                        let note = "The file's uncommitted changes were stashed first.";
                        Ok(stashed.then(|| note.to_string()))
                    },
                    window,
                    cx,
                )
            }
            Act::CopyPatch(hash) => self.read(
                move |repo| repo.patch(&hash),
                |tab, result, _, cx| match result {
                    Ok(patch) => cx.write_to_clipboard(ClipboardItem::new_string(patch)),
                    Err(err) => tab.error = Some(reason(&err)),
                },
                window,
                cx,
            ),
            Act::RenameBranch(name) => self.ask(
                format!("New name of {name}"),
                "Rename Branch",
                &name.clone(),
                window,
                cx,
                move |tab, to, window, cx| {
                    let to = nv_scm::sanitize_branch_name(&to, "-");
                    tab.operate(
                        format!("Renaming {name}"),
                        None,
                        move |r| r.rename_a_branch(&name, &to).map(|_| None),
                        window,
                        cx,
                    )
                },
            ),
            Act::Ai(job, pick) => {
                if self.picked.as_ref() != Some(&pick) {
                    self.pick(pick, window, cx);
                }
                self.ask_ai(job, window, cx)
            }
            Act::Run(command) => self.on_workbench(window, cx, move |wb, window, cx| {
                wb.run_command(command, window, cx)
            }),
        }
    }

    // ---- menus -------------------------------------------------------------------------------

    fn show_menu(
        &mut self,
        items: Vec<Vec<(String, Act)>>,
        at: At<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu.clear();
        let mut entries = Vec::new();
        for group in items.into_iter().filter(|g| !g.is_empty()) {
            if !entries.is_empty() {
                entries.push(Entry::Separator);
            }
            // What has a menu's name before it is a row of that submenu.
            let mut under: Option<(String, Vec<Entry>)> = None;
            for (label, act) in group {
                let id = format!("{MENU_ID}{}", self.menu.len());
                self.menu.push(act);
                match label.split_once(SUBMENU) {
                    Some((menu, row)) => {
                        let (_, rows) = under.get_or_insert_with(|| (menu.into(), Vec::new()));
                        rows.push(Entry::item(id, row.to_string()));
                    }
                    None => entries.push(Entry::item(id, label)),
                }
            }
            if let Some((menu, rows)) = under {
                entries.push(Entry::submenu(menu, rows));
            }
        }
        self.on_workbench(window, cx, move |wb, window, cx| {
            wb.present_context_menu(
                entries,
                pointer_anchor(at),
                nv_command::Args::none(),
                Restore::Previous,
                MenuTarget::Global,
                window,
                cx,
            )
        });
    }

    pub fn run_menu(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(act) = self.menu.get(ix).cloned() {
            self.act(act, window, cx);
        }
    }

    /// The branch HEAD is on, or `HEAD`.
    pub(super) fn head_name(&self) -> String {
        let head = self.refs.head.as_ref();
        head.and_then(|h| h.branch.clone())
            .unwrap_or_else(|| "HEAD".into())
    }

    pub fn commit_menu(
        &mut self,
        ix: usize,
        at: At<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(c) = self.shown.get(ix).cloned() else {
            return;
        };
        if c.hash.is_empty() {
            let items = vec![
                vec![
                    ("Open Source Control".into(), Act::Run("workbench.view.scm")),
                    ("Stash".into(), Act::Run("git.stash")),
                ],
                Self::ai_items(Pick::Working),
            ];
            return self.show_menu(items, at, window, cx);
        }
        let items = self.commit_items(&c);
        self.show_menu(items, at, window, cx);
    }

    fn commit_items(&self, c: &GraphCommit) -> Vec<Vec<(String, Act)>> {
        let h = || c.hash.clone();
        let head = self.head_name();
        let is_head = self.refs.head.as_ref().is_some_and(|p| p.commit == c.hash);
        let merge = c.parents.len() > 1;
        let mut go = Vec::new();
        for l in &c.labels {
            match l.kind {
                LabelKind::Local => go.push((
                    format!("Checkout '{}'", l.name),
                    Act::Checkout(l.name.clone()),
                )),
                LabelKind::Remote => go.push((
                    format!("Checkout '{}'", l.name),
                    Act::CheckoutRemote(l.name.clone()),
                )),
                _ => {}
            }
        }
        go.push(("Checkout This Commit".into(), Act::CheckoutCommit(h())));
        let mut change = Vec::new();
        if !is_head {
            change.push((format!("Cherry-Pick onto '{head}'"), Act::CherryPick(h())));
        }
        change.push(("Revert This Commit".into(), Act::Revert(h(), merge)));
        let mut history = vec![(
            "Edit Commits after This One…".into(),
            Act::PlanRebase(Some(h())),
        )];
        if is_head {
            history.clear();
        }
        history.push((
            "Edit Commits from This One…".into(),
            Act::PlanRebase(c.parents.first().cloned()),
        ));
        if !is_head {
            for (what, mode) in [
                ("Keep Changes Staged", ResetMode::Soft),
                ("Keep Changes", ResetMode::Mixed),
                ("Match This Commit's Files", ResetMode::Hard),
            ] {
                history.push((
                    format!("Reset '{head}' Here{SUBMENU}{what}"),
                    Act::Reset(h(), mode),
                ));
            }
        }
        let mut look = Vec::new();
        if !is_head {
            look.push((
                format!("Compare with '{head}'"),
                Act::Compare(h(), head.clone()),
            ));
        }
        if let Some(Pick::Commit(other)) = &self.picked
            && *other != c.hash
        {
            look.push((
                format!("Compare with Selected ({})", short(other)),
                Act::Compare(other.clone(), h()),
            ));
        }
        let mut copy = vec![
            ("Copy Hash".into(), Act::Copy("Hash", h())),
            (
                "Copy Message".into(),
                Act::Copy("Message", c.subject.clone()),
            ),
        ];
        if !merge {
            copy.push(("Copy as Patch".into(), Act::CopyPatch(h())));
        }
        if let Some(web) = &self.refs.web {
            let url = web.commit(&c.hash);
            copy.push(("Copy Link".into(), Act::Copy("Link", url.clone())));
            copy.push((format!("Open on {}", web.name()), Act::OpenUrl(url)));
        }
        vec![
            go,
            vec![
                ("Create Branch Here…".into(), Act::NewBranch(h())),
                ("Create Tag Here…".into(), Act::NewTag(h())),
                ("Create Worktree Here…".into(), Act::NewWorktree(h())),
            ],
            change,
            history,
            look,
            Self::ai_items(Pick::Commit(h())),
            copy,
        ]
    }

    pub fn side_menu(
        &mut self,
        ix: usize,
        at: At<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.side.get(ix).copied() else {
            return;
        };
        let refs = self.refs.clone();
        let head = self.head_name();
        let items = match row {
            SideRow::Branch(i) => {
                let b = &refs.branches[i];
                let n = || b.name.clone();
                let mut go = Vec::new();
                let mut join = Vec::new();
                let mut end = Vec::new();
                if !b.current {
                    go.push(match b.remote {
                        true => ("Checkout".into(), Act::CheckoutRemote(n())),
                        false => ("Checkout".into(), Act::Checkout(n())),
                    });
                    join.push((format!("Merge into '{head}'"), Act::Merge(n())));
                    join.push((format!("Rebase '{head}' onto This"), Act::RebaseOnto(n())));
                    join.push((
                        format!("Compare with '{head}'"),
                        Act::Compare(n(), head.clone()),
                    ));
                    end.push(match b.remote {
                        true => ("Delete on Remote…".into(), Act::DeleteRemoteBranch(n())),
                        false => ("Delete Branch".into(), Act::DeleteBranch(n())),
                    });
                }
                if let Some(up) = b.upstream.as_ref().filter(|_| !b.gone) {
                    join.push((
                        format!("Compare with '{up}'"),
                        Act::Compare(up.clone(), n()),
                    ));
                }
                go.push(("Show Only This Branch".into(), Act::Only(n())));
                if !b.remote {
                    go.push(("Rename Branch…".into(), Act::RenameBranch(n())));
                }
                let mut copy = vec![("Copy Name".into(), Act::Copy("Name", n()))];
                if let Some(web) = &refs.web {
                    // On the host a remote branch has no remote's name before it.
                    let bare = match b.remote {
                        true => b.name.split_once('/').map_or(b.name.as_str(), |(_, n)| n),
                        false => b.name.as_str(),
                    };
                    let host = web.name();
                    copy.push((format!("Open on {host}"), Act::OpenUrl(web.branch(bare))));
                    copy.push((
                        "Start a Pull Request…".into(),
                        Act::OpenUrl(web.new_pull_request(bare)),
                    ));
                }
                let new = vec![
                    ("Create Branch from Here…".into(), Act::NewBranch(n())),
                    ("Create Worktree from Here…".into(), Act::NewWorktree(n())),
                ];
                vec![go, new, join, copy, end]
            }
            SideRow::Stash(i) => {
                let s = &refs.stashes[i];
                vec![
                    vec![
                        ("Apply".into(), Act::StashApply(s.index)),
                        ("Pop".into(), Act::StashPop(s.index)),
                    ],
                    Self::ai_items(Pick::Stash(s.hash.clone())),
                    vec![(
                        "Copy Message".into(),
                        Act::Copy("Message", s.description.clone()),
                    )],
                    vec![("Delete…".into(), Act::StashDrop(s.index))],
                ]
            }
            SideRow::Tag(i) => {
                let t = &refs.tags[i];
                vec![
                    vec![
                        ("Checkout".into(), Act::CheckoutCommit(t.commit.clone())),
                        (
                            "Create Branch from Here…".into(),
                            Act::NewBranch(t.name.clone()),
                        ),
                    ],
                    vec![
                        (
                            format!("Compare with '{head}'"),
                            Act::Compare(t.name.clone(), head.clone()),
                        ),
                        ("Copy Name".into(), Act::Copy("Name", t.name.clone())),
                    ],
                    vec![("Delete Tag…".into(), Act::DeleteTag(t.name.clone()))],
                ]
            }
            SideRow::Worktree(i) => {
                let w = &refs.worktrees[i];
                let path = w.path.clone();
                let mut out = vec![vec![(
                    "Copy Path".into(),
                    Act::Copy("Path", path.display().to_string()),
                )]];
                if path != self.root {
                    let open = ("Open in New Window".into(), Act::OpenWorktree(path.clone()));
                    out.insert(0, vec![open]);
                    // The first is the repository itself.
                    if i > 0 {
                        out.push(vec![("Remove…".into(), Act::RemoveWorktree(path))]);
                    }
                }
                out
            }
            SideRow::Header(..) | SideRow::Person(_) => return,
        };
        self.show_menu(items, at, window, cx);
    }

    pub(super) fn file_menu(
        &mut self,
        ix: usize,
        at: At<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = self.detail.clone() else { return };
        let Some(file) = d.files.get(ix) else { return };
        let name = file.path.display().to_string();
        let mut copy = vec![("Copy Path".into(), Act::Copy("Path", name.clone()))];
        if let Some(web) = self.refs.web.as_ref().filter(|_| !d.hash.is_empty()) {
            let url = web.file(&name, &d.hash, None);
            copy.push(("Copy Link".into(), Act::Copy("Link", url.clone())));
            copy.push((format!("Open on {}", web.name()), Act::OpenUrl(url)));
        }
        let mut versions = Vec::new();
        if !d.hash.is_empty() {
            let (now, before) = (file.path.clone(), file.old_path.clone());
            if file.status != nv_scm::inspect::FileStatus::Deleted {
                versions.push((
                    "Compare with the File Now".into(),
                    Act::CompareNow(d.hash.clone(), now.clone()),
                ));
                versions.push((
                    "Restore This Version".into(),
                    Act::RestoreFile(d.hash.clone(), now.clone()),
                ));
            }
            if file.status != nv_scm::inspect::FileStatus::Added {
                versions.push((
                    "Restore the Version Before".into(),
                    Act::RestoreFile(d.from.clone(), before.unwrap_or(now)),
                ));
            }
        }
        let items = vec![
            versions,
            vec![
                ("Open File".into(), Act::OpenFile(file.path.clone())),
                ("File History".into(), Act::FileHistory(file.path.clone())),
            ],
            copy,
        ];
        self.show_menu(items, at, window, cx);
    }

    fn start_plan(&mut self, base: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let on = base.clone();
        self.read(
            move |repo| {
                let steps = repo.rebase_plan(on.as_deref())?;
                let pushed = match steps.first() {
                    Some(first) => repo.is_pushed(&first.hash)?,
                    None => false,
                };
                Ok((steps, pushed))
            },
            move |tab, result, window, cx| {
                match result {
                    Ok((steps, _)) if steps.is_empty() => {
                        tab.error = Some("There are no commits to edit after this one.".into())
                    }
                    Ok((steps, pushed)) => {
                        tab.plan = Some(Plan::new(base, steps, pushed));
                        window.focus(&tab.focus.clone(), cx);
                    }
                    Err(err) => tab.error = Some(reason(&err)),
                }
                cx.notify();
            },
            window,
            cx,
        );
    }
}
