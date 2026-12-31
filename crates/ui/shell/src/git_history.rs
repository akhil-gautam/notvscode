//! The git extension's history commands (git ext 1.141.0 `CommandCenter`,
//! `extensions/git/dist/main.js`: `_stash` 677064, `pickStash` 681185, `stashPop*`/`Apply*`/
//! `Drop*` 679143, `merge`/`rebase` 660197, `_deleteBranch`/`renameBranch` 659135,
//! `createTag` 689863, `deleteRemoteTag` 667271, `cherryPick` 673002, `undoCommit` 650456):
//! stash, merge, rebase, tags, undo, amend, cherry-pick, and renaming and deleting branches.
//! The operations are [`nv_scm::history`]'s; this is the pickers, questions and messages.
//!
//! Deviations: no `git.stashView` (a multi-diff editor) and no `*AmendNoVerify` variants;
//! `git.stashPopEditor` and its siblings (`when: false`) are not registered; Escape in the tag
//! message box cancels the tag (the extension tags without a message); no editor-based
//! commit input (`git.useEditorAsCommitInput`).
use crate::{
    branch_picker::{BRANCH_NAME_PROMPT, CheckoutStep, PickPurpose},
    documents::update_workbench,
    git_remote::RemoteKind,
    globals::AppHandler,
    pickers::{PickAction, PickItem},
    quick_input::InputPurpose,
    scm::register,
    scm_sync::LocalOp,
    workbench::Workbench,
};
use gpui::{Context, PromptLevel, Window};
use nv_command::Registry;
use nv_keymap::WhenExpr;
use nv_scm::{
    CherryPickOutcome, GitErrorCode, Ref, RefKind, Repository, ScmError, Stash, from_now,
    sanitize_branch_name, short_from_now,
};
use regex::Regex;
use std::{
    collections::HashMap,
    sync::{LazyLock, OnceLock},
};

/// What follows a stash made for the checkout picker: the checkout of `target`, then with
/// `pop` (Migrate Changes) `stashPopLatest`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StashThen {
    pub target: Ref,
    pub pop: bool,
}

pub mod strings {
    pub const NO_STAGED_CHANGES: &str = "There are no staged changes to stash.";
    pub const NO_CHANGES: &str = "There are no changes to stash.";
    pub const SAVE_ALL_AND_STASH: &str = "Save All & Stash";
    pub const STASH_ANYWAY: &str = "Stash Anyway";
    pub const STASH_PROMPT: &str = "Optionally provide a stash message";
    pub const STASH_PLACEHOLDER: &str = "Stash message";
    pub const NO_INITIAL_COMMIT: &str = "The repository does not have any commits. Please make an initial commit before creating a stash.";
    pub const NO_STASHES: &str = "There are no stashes in the repository.";
    pub const NO_STASHES_ROW: &str = "$(info) This repository has no stashes.";
    pub const PICK_POP: &str = "Pick a stash to pop";
    pub const PICK_APPLY: &str = "Pick a stash to apply";
    pub const PICK_DROP: &str = "Pick a stash to drop";
    pub const YES: &str = "Yes";
    pub const CANCEL: &str = "Cancel";
    pub const DROP_ALL_ONE: &str = "Are you sure you want to drop ALL stashes? There is 1 stash that will be subject to pruning, and MAY BE IMPOSSIBLE TO RECOVER.";
    pub const UNDO_NO_COMMIT: &str = "Can't undo because HEAD doesn't point to any commit.";
    pub const UNDO_MERGE: &str =
        "The last commit was a merge commit. Are you sure you want to undo it?";
    pub const UNDO_MERGE_BUTTON: &str = "Undo merge commit";
    pub const TAG_NAME_PLACEHOLDER: &str = "Tag name";
    pub const TAG_NAME_PROMPT: &str = "Please provide a tag name";
    pub const TAG_MESSAGE_PLACEHOLDER: &str = "Message";
    pub const TAG_MESSAGE_PROMPT: &str = "Please provide a message to annotate the tag";
    pub const NO_TAGS_ROW: &str = "$(info) This repository has no tags.";
    pub const PICK_DELETE_TAG: &str = "Select a tag to delete";
    pub const NO_PUSH_REMOTES: &str = "Your repository has no remotes configured to push to.";
    pub const PICK_REMOTE_FOR_TAG: &str = "Select a remote to delete a tag from";
    pub const PICK_REMOTE_TAG: &str = "Select a remote tag to delete";
    pub const CHERRY_PLACEHOLDER: &str = "Commit Hash";
    pub const CHERRY_PROMPT: &str = "Please provide the commit hash";
    pub const CHERRY_EMPTY: &str = "The changes are already present in the current branch.";
    pub const BRANCH_PLACEHOLDER: &str = "Branch name";
    pub const INVALID_BRANCH: &str = "Invalid branch name";
    pub const DELETE_BRANCH_BUTTON: &str = "Delete Branch";

    pub fn drop_all_many(n: usize) -> String {
        format!(
            "Are you sure you want to drop ALL stashes? There are {n} stashes that will be subject to pruning, and MAY BE IMPOSSIBLE TO RECOVER."
        )
    }
    pub fn drop_one(description: &str) -> String {
        format!("Are you sure you want to drop the stash: {description}?")
    }
    pub fn unsaved_one(name: &str) -> String {
        format!(
            "The following file has unsaved changes which won't be included in the stash if you proceed: {name}.\n\nWould you like to save it before stashing?"
        )
    }
    pub fn unsaved_many(n: usize) -> String {
        format!("There are {n} unsaved files.\n\nWould you like to save them before stashing?")
    }
    pub fn no_remote_tags(remote: &str) -> String {
        format!("$(info) Remote \"{remote}\" has no tags.")
    }
    pub fn branch_exists(name: &str) -> String {
        format!("A branch named \"{name}\" already exists")
    }
    pub fn not_fully_merged(name: &str) -> String {
        format!("The branch \"{name}\" is not fully merged. Delete anyway?")
    }
}

/// `config.git.enabled && !git.missing && gitOpenRepositoryCount != 0`.
const PALETTE_BASE: &str = "config.git.enabled && !git.missing && gitOpenRepositoryCount != 0";

/// What a command adds to [`PALETTE_BASE`].
#[derive(Clone, Copy, PartialEq, Eq)]
enum Gate {
    Base,
    MergeInProgress,
    RebaseInProgress,
    CherryPickInProgress,
    Git235,
}

impl Gate {
    fn when(self) -> String {
        let extra = match self {
            Gate::Base => return PALETTE_BASE.into(),
            Gate::MergeInProgress => "gitMergeInProgress",
            Gate::RebaseInProgress => "gitRebaseInProgress",
            Gate::CherryPickInProgress => "gitCherryPickInProgress",
            Gate::Git235 => "gitVersion2.35",
        };
        format!("{PALETTE_BASE} && {extra}")
    }
}

/// The commands, with their palette conditions (package.json `commandPalette`).
const COMMANDS: &[(&str, &str, Gate)] = &[
    ("git.stash", "Stash", Gate::Base),
    (
        "git.stashIncludeUntracked",
        "Stash (Include Untracked)",
        Gate::Base,
    ),
    ("git.stashStaged", "Stash Staged", Gate::Git235),
    ("git.stashPop", "Pop Stash...", Gate::Base),
    ("git.stashPopLatest", "Pop Latest Stash", Gate::Base),
    ("git.stashApply", "Apply Stash...", Gate::Base),
    ("git.stashApplyLatest", "Apply Latest Stash", Gate::Base),
    ("git.stashDrop", "Drop Stash...", Gate::Base),
    ("git.stashDropAll", "Drop All Stashes...", Gate::Base),
    ("git.merge", "Merge...", Gate::Base),
    ("git.mergeAbort", "Abort Merge", Gate::MergeInProgress),
    ("git.rebase", "Rebase Branch...", Gate::Base),
    ("git.rebaseAbort", "Abort Rebase", Gate::RebaseInProgress),
    ("git.createTag", "Create Tag...", Gate::Base),
    ("git.deleteTag", "Delete Tag...", Gate::Base),
    ("git.deleteRemoteTag", "Delete Remote Tag...", Gate::Base),
    ("git.undoCommit", "Undo Last Commit", Gate::Base),
    ("git.commitAmend", "Commit (Amend)", Gate::Base),
    ("git.commitStagedAmend", "Commit Staged (Amend)", Gate::Base),
    ("git.commitAllAmend", "Commit All (Amend)", Gate::Base),
    ("git.cherryPick", "Cherry Pick...", Gate::Base),
    (
        "git.cherryPickAbort",
        "Abort Cherry Pick",
        Gate::CherryPickInProgress,
    ),
    ("git.renameBranch", "Rename Branch...", Gate::Base),
    ("git.deleteBranch", "Delete Branch...", Gate::Base),
    (
        "git.deleteRemoteBranch",
        "Delete Remote Branch...",
        Gate::Base,
    ),
];

pub fn is_history_command(id: &str) -> bool {
    COMMANDS.iter().any(|(c, _, _)| *c == id)
}

/// Whether the palette lists `id` under `ctx`.
pub fn palette_lists(id: &str, ctx: &nv_keymap::ContextKeys) -> bool {
    static PARSED: OnceLock<HashMap<&'static str, WhenExpr>> = OnceLock::new();
    PARSED
        .get_or_init(|| {
            COMMANDS
                .iter()
                .filter_map(|(id, _, gate)| Some((*id, WhenExpr::parse(&gate.when()).ok()?)))
                .collect()
        })
        .get(id)
        .is_some_and(|e| e.eval(ctx))
}

pub fn register_git_history_commands(reg: &mut Registry<AppHandler>) {
    for &(id, title, _) in COMMANDS {
        register(reg, id, title, Some("Git"), move |wb, w, cx| {
            wb.run_history_command(id, w, cx)
        });
    }
}

/// A row of the stash and tag pickers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryChoice {
    Stash {
        op: StashOp,
        index: usize,
        description: String,
    },
    DeleteTag(String),
    /// The remote picked to delete a tag from; its tags are read next.
    TagRemote(String),
    DeleteRemoteTag {
        remote: String,
        name: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StashOp {
    Pop,
    Apply,
    Drop,
}

/// `_createTag`'s name clean-up: every match of this becomes `-`.
static TAG_INVALID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\.|/\.|\.\.|~|\^|:|/$|\.lock$|\.lock/|\\|\*|\s|^\s*$|\.$").expect("a regex")
});

pub fn sanitize_tag_name(name: &str) -> String {
    TAG_INVALID.replace_all(name, "-").into_owned()
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

impl Workbench {
    /// A mutating operation ([`run_git_result`](Self::run_git_result) with progress) showing a
    /// failure the way the extension does.
    fn run_history_shown(
        &mut self,
        op: impl FnOnce(&Repository) -> Result<(), ScmError> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_git_result(
            Some(LocalOp::History),
            op,
            |wb, result, window, cx| {
                if let Err(err) = result {
                    wb.present_git_error(err, window, cx);
                }
            },
            window,
            cx,
        );
    }

    pub(crate) fn run_history_command(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match id {
            "git.stash" => self.git_stash(false, false, None, window, cx),
            "git.stashIncludeUntracked" => self.git_stash(true, false, None, window, cx),
            "git.stashStaged" => self.git_stash(false, true, None, window, cx),
            "git.stashPop" => self.pick_stash(StashOp::Pop, window, cx),
            "git.stashApply" => self.pick_stash(StashOp::Apply, window, cx),
            "git.stashDrop" => self.pick_stash(StashOp::Drop, window, cx),
            "git.stashPopLatest" => self.stash_latest(StashOp::Pop, window, cx),
            "git.stashApplyLatest" => self.stash_latest(StashOp::Apply, window, cx),
            "git.stashDropAll" => self.git_stash_drop_all(window, cx),
            "git.merge" => self.pick_ref(PickPurpose::Merge, window, cx),
            "git.mergeAbort" => self.run_history_shown(|r| r.merge_abort(), window, cx),
            "git.rebase" => self.pick_ref(PickPurpose::Rebase, window, cx),
            "git.rebaseAbort" => self.run_history_shown(|r| r.rebase_abort(), window, cx),
            "git.createTag" => self.show_input_box(
                strings::TAG_NAME_PLACEHOLDER,
                strings::TAG_NAME_PROMPT,
                InputPurpose::TagName,
                window,
                cx,
            ),
            "git.deleteTag" => self.git_delete_tag(window, cx),
            "git.deleteRemoteTag" => self.git_delete_remote_tag(window, cx),
            "git.undoCommit" => self.git_undo_commit(window, cx),
            "git.commitAmend" => self.commit_amend(None, window, cx),
            "git.commitStagedAmend" => self.commit_amend(Some(false), window, cx),
            "git.commitAllAmend" => self.commit_amend(Some(true), window, cx),
            "git.cherryPick" => self.show_input_box(
                strings::CHERRY_PLACEHOLDER,
                strings::CHERRY_PROMPT,
                InputPurpose::CherryPickHash,
                window,
                cx,
            ),
            "git.cherryPickAbort" => self.run_history_shown(|r| r.cherry_pick_abort(), window, cx),
            "git.renameBranch" => self.git_rename_branch(window, cx),
            "git.deleteBranch" => self.pick_ref(PickPurpose::DeleteBranch, window, cx),
            "git.deleteRemoteBranch" => self.pick_ref(PickPurpose::DeleteRemoteBranch, window, cx),
            _ => {}
        }
    }

    // ---- stash ----

    /// The checkout picker's Stash & Checkout and Migrate Changes (GE 657285):
    /// `_stash(repository, true)`, and only when it stashed, the checkout.
    pub(crate) fn stash_before_checkout(
        &mut self,
        then: StashThen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.git_stash(true, false, Some(then), window, cx)
    }

    /// `_stash`: nothing to stash says so; unsaved files are asked about; then the message.
    /// `then` runs once the stash is made (the checkout picker's flow); every early return
    /// is `_stash`'s `false`, which skips it.
    fn git_stash(
        &mut self,
        untracked: bool,
        staged: bool,
        then: Option<StashThen>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.scm.state() else {
            return;
        };
        let _ = untracked;
        // `git.untrackedChanges` is `mixed`: untracked files are in the working tree group.
        let no_working = state.working_tree.is_empty();
        let no_index = state.index.is_empty();
        if staged {
            if no_index {
                self.notify_info(strings::NO_STAGED_CHANGES, cx);
                return;
            }
        } else if no_working && no_index {
            self.notify_info(strings::NO_CHANGES, cx);
            return;
        }
        let setting = match self
            .settings
            .value("git.promptToSaveFilesBeforeStash")
            .as_ref()
            .and_then(|v| v.as_str())
        {
            Some("never") => nv_settings::PromptToSave::Never,
            Some("staged") => nv_settings::PromptToSave::Staged,
            _ => nv_settings::PromptToSave::Always,
        };
        let unsaved = self.unsaved_in_repo(setting, cx);
        if unsaved.is_empty() {
            return self.ask_stash_message(untracked, staged, then, window, cx);
        }
        let message = match unsaved.as_slice() {
            [(_, name, _)] => strings::unsaved_one(name),
            many => strings::unsaved_many(many.len()),
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            &message,
            None,
            &[strings::SAVE_ALL_AND_STASH, strings::STASH_ANYWAY, "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            match answer.await {
                Ok(0) => {
                    let saves = update_workbench(&this, cx, move |wb, window, cx| {
                        unsaved
                            .iter()
                            .map(|(id, _, _)| wb.save_document(*id, false, window, cx))
                            .collect::<Vec<_>>()
                    })
                    .await;
                    for save in saves.unwrap_or_default() {
                        save.await;
                    }
                }
                Ok(1) => {}
                _ => return,
            }
            update_workbench(&this, cx, move |wb, window, cx| {
                wb.ask_stash_message(untracked, staged, then, window, cx)
            })
            .await;
        })
        .detach();
    }

    fn ask_stash_message(
        &mut self,
        untracked: bool,
        staged: bool,
        then: Option<StashThen>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_input_box(
            strings::STASH_PLACEHOLDER,
            strings::STASH_PROMPT,
            InputPurpose::StashMessage {
                untracked,
                staged,
                then,
            },
            window,
            cx,
        );
        // `git.useCommitInputAsStashMessage`: the commit input's text starts the box, unless it
        // is the untouched `commitTemplate` (MERGE_MSG, SQUASH_MSG or `commit.template`):
        // `(!commitTemplate || value !== commitTemplate) && (c = value)` (1.143.0 GE 682122).
        let use_input = self
            .settings
            .value("git.useCommitInputAsStashMessage")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let text = self.scm_input_text(cx);
        if use_input && !text.is_empty() && text != self.scm.input.template {
            self.set_quick_text(&text, cx);
        }
    }

    /// `createStash`, with the message typed; then `then`'s checkout.
    pub(crate) fn stash_message_entered(
        &mut self,
        text: String,
        untracked: bool,
        staged: bool,
        then: Option<StashThen>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_git_result(
            Some(LocalOp::History),
            move |r| r.stash(Some(&text), untracked, staged),
            move |wb, result, window, cx| match result {
                Err(ScmError::Git { stderr, .. })
                    if stderr.contains("You do not have the initial commit yet") =>
                {
                    wb.notify_info(strings::NO_INITIAL_COMMIT, cx);
                }
                Err(err) => wb.present_git_error(err, window, cx),
                Ok(()) => {
                    if let Some(StashThen { target, pop }) = then {
                        let step = if pop {
                            CheckoutStep::PopLatest
                        } else {
                            CheckoutStep::Again
                        };
                        wb.checkout_picked(target, step, window, cx);
                    }
                }
            },
            window,
            cx,
        );
    }

    /// `pickStash` for pop, apply and drop: the stashes (or one "no stashes" row).
    fn pick_stash(&mut self, op: StashOp, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = match op {
            StashOp::Pop => strings::PICK_POP,
            StashOp::Apply => strings::PICK_APPLY,
            StashOp::Drop => strings::PICK_DROP,
        };
        self.run_git_result(
            None,
            |r| r.stash_list(),
            move |wb, result, window, cx| match result {
                Ok(stashes) => {
                    let items = stash_items(op, &stashes);
                    wb.pick(placeholder, items, window, cx);
                }
                Err(err) => wb.present_git_error(err, window, cx),
            },
            window,
            cx,
        );
    }

    /// `stashPopLatest`.
    pub(crate) fn stash_pop_latest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stash_latest(StashOp::Pop, window, cx)
    }

    /// `stashPopLatest` and `stashApplyLatest`.
    fn stash_latest(&mut self, op: StashOp, window: &mut Window, cx: &mut Context<Self>) {
        self.run_git_result(
            None,
            |r| r.stash_list(),
            move |wb, result, window, cx| match result {
                Ok(stashes) if stashes.is_empty() => {
                    wb.notify_info(strings::NO_STASHES, cx);
                }
                Ok(_) => wb.stash_apply_or_pop(op, None, window, cx),
                Err(err) => wb.present_git_error(err, window, cx),
            },
            window,
            cx,
        );
    }

    fn stash_apply_or_pop(
        &mut self,
        op: StashOp,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_history_shown(
            move |r| match op {
                StashOp::Pop => r.stash_pop(index, false),
                StashOp::Apply => r.stash_apply(index, false),
                StashOp::Drop => index.map_or(Ok(()), |i| r.stash_drop(i)),
            },
            window,
            cx,
        );
    }

    /// A modal question with one button and the implicit Cancel: `then` runs for the button.
    pub(crate) fn confirm(
        &mut self,
        message: &str,
        button: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
    ) {
        self.ask(
            PromptLevel::Warning,
            message,
            &[button, strings::CANCEL],
            window,
            cx,
            move |wb, ix, window, cx| {
                if ix == 0 {
                    then(wb, window, cx);
                }
            },
        );
    }

    /// `stashDropAll`: a modal question with the count.
    fn git_stash_drop_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_git_result(
            None,
            |r| r.stash_list(),
            |wb, result, window, cx| match result {
                Ok(stashes) if stashes.is_empty() => {
                    wb.notify_info(strings::NO_STASHES, cx);
                }
                Ok(stashes) => {
                    let message = if stashes.len() == 1 {
                        strings::DROP_ALL_ONE.to_string()
                    } else {
                        strings::drop_all_many(stashes.len())
                    };
                    wb.confirm(&message, strings::YES, window, cx, |wb, window, cx| {
                        wb.run_history_shown(|r| r.stash_drop_all(), window, cx)
                    });
                }
                Err(err) => wb.present_git_error(err, window, cx),
            },
            window,
            cx,
        );
    }

    // ---- pickers' rows ----

    /// A row of the stash and tag pickers.
    pub(crate) fn run_history_choice(
        &mut self,
        choice: HistoryChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match choice {
            HistoryChoice::Stash {
                op: StashOp::Drop,
                index,
                description,
            } => self.confirm(
                &strings::drop_one(&description),
                strings::YES,
                window,
                cx,
                move |wb, window, cx| {
                    wb.run_history_shown(move |r| r.stash_drop(index), window, cx)
                },
            ),
            HistoryChoice::Stash { op, index, .. } => {
                self.stash_apply_or_pop(op, Some(index), window, cx)
            }
            HistoryChoice::DeleteTag(name) => {
                self.run_history_shown(move |r| r.delete_tag(&name), window, cx)
            }
            HistoryChoice::TagRemote(remote) => self.pick_remote_tag(remote, window, cx),
            HistoryChoice::DeleteRemoteTag { remote, name } => {
                self.delete_remote_ref(remote, name, window, cx)
            }
        }
    }

    // ---- merge, rebase ----

    #[doc(hidden)]
    pub fn merge_ref(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.run_history_shown(move |r| r.merge(&name), window, cx);
    }

    pub(crate) fn rebase_onto(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_history_shown(move |r| r.rebase(&name), window, cx);
    }

    // ---- tags ----

    pub(crate) fn tag_name_entered(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if text.is_empty() {
            return;
        }
        self.show_input_box(
            strings::TAG_MESSAGE_PLACEHOLDER,
            strings::TAG_MESSAGE_PROMPT,
            InputPurpose::TagMessage { name: text },
            window,
            cx,
        );
    }

    /// An empty message makes a lightweight tag.
    pub(crate) fn tag_message_entered(
        &mut self,
        name: String,
        message: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = sanitize_tag_name(&name);
        self.run_history_shown(
            move |r| r.create_tag(&name, Some(&message), None),
            window,
            cx,
        );
    }

    /// `git.deleteTag`: the local tags (or one "no tags" row).
    fn git_delete_tag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The details (the date) show only with `git.showReferenceDetails`.
        let show_details = self.settings.settings().git.show_reference_details;
        self.run_git_result(
            None,
            |r| r.refs(),
            move |wb, result, window, cx| match result {
                Ok(refs) => {
                    let now = unix_now();
                    let mut items: Vec<PickItem> = refs
                        .iter()
                        .filter(|r| r.kind == RefKind::Tag)
                        .map(|r| {
                            let description = match &r.details {
                                Some(d) if show_details => from_now(d.date, now),
                                _ => format!("Tag at {}", r.short_commit()),
                            };
                            PickItem::new(
                                format!("$(tag) {}", r.name),
                                PickAction::History(HistoryChoice::DeleteTag(r.name.clone())),
                            )
                            .described(Some(description))
                        })
                        .collect();
                    if items.is_empty() {
                        items.push(PickItem::new(strings::NO_TAGS_ROW, PickAction::Nothing));
                    }
                    wb.pick(strings::PICK_DELETE_TAG, items, window, cx);
                }
                Err(err) => wb.present_git_error(err, window, cx),
            },
            window,
            cx,
        );
    }

    /// `git.deleteRemoteTag`: the remote (when there are several), then its tags.
    fn git_delete_remote_tag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_repo_view(window, cx, |wb, view, window, cx| {
            let remotes: Vec<_> = view
                .remotes
                .iter()
                .filter(|r| r.push_url.is_some())
                .collect();
            match remotes.as_slice() {
                [] => {
                    wb.notify_error(strings::NO_PUSH_REMOTES, cx);
                }
                [one] => wb.pick_remote_tag(one.name.clone(), window, cx),
                many => {
                    let items = many
                        .iter()
                        .map(|r| {
                            PickItem::new(
                                format!("$(cloud) {}", r.name),
                                PickAction::History(HistoryChoice::TagRemote(r.name.clone())),
                            )
                            .described(r.fetch_url.clone())
                        })
                        .collect();
                    wb.pick(strings::PICK_REMOTE_FOR_TAG, items, window, cx);
                }
            }
        });
    }

    /// The tag picker of `remote`, its `ls-remote` read started at once (a test hook).
    #[doc(hidden)]
    pub fn pick_remote_tag_for_test(
        &mut self,
        remote: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pick_remote_tag(remote, window, cx)
    }

    /// The token the window's going cancels (a test hook).
    #[doc(hidden)]
    pub fn scm_window_cancel_token(&self) -> nv_process::CancelToken {
        self.scm.window_cancel.clone()
    }

    /// `getRemoteRefs(remote, {tags: true})` and the tag picker over it. `GetRemoteRefs` is a
    /// read (GE 428925: `readOnly`, no progress): it runs beside a remote operation, shows no
    /// progress and refreshes nothing. Closing the window cancels it (`Scm::window_cancel`).
    fn pick_remote_tag(&mut self, remote: String, window: &mut Window, cx: &mut Context<Self>) {
        let name = remote.clone();
        let window_cancel = self.scm.window_cancel.clone();
        self.run_git_read(
            move |repo| {
                // Its stderr lines go to the Git log only; the window's going cancels it.
                let mut on_line = |_: &str| {};
                repo.remote_tags(
                    &name,
                    &mut nv_scm::Progress {
                        cancel: window_cancel,
                        on_line: &mut on_line,
                    },
                )
            },
            move |wb, result, window, cx| match result {
                Ok(tags) => {
                    let mut items: Vec<PickItem> = tags
                        .into_iter()
                        .map(|(name, commit)| {
                            let short: String = commit.chars().take(7).collect();
                            PickItem::new(
                                format!("$(tag) {name}"),
                                PickAction::History(HistoryChoice::DeleteRemoteTag {
                                    remote: remote.clone(),
                                    name,
                                }),
                            )
                            .described(Some(format!("Remote tag at {short}")))
                        })
                        .collect();
                    if items.is_empty() {
                        items.push(PickItem::new(
                            strings::no_remote_tags(&remote),
                            PickAction::Nothing,
                        ));
                    }
                    wb.pick(strings::PICK_REMOTE_TAG, items, window, cx);
                }
                Err(err) => wb.present_git_error(err, window, cx),
            },
            window,
            cx,
        );
    }

    /// `push <remote> --delete <name>` (a remote tag or branch).
    fn delete_remote_ref(
        &mut self,
        remote: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_remote(
            RemoteKind::DeleteRef,
            "Deleting",
            move |repo, p| repo.delete_remote_branch(&remote, &name, p),
            |_, (), _, _| {},
            window,
            cx,
        );
    }

    // ---- undo ----

    /// `undoCommit`: a merge commit is asked about; the message goes to the commit box.
    fn git_undo_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.scm.state() else {
            return;
        };
        if state.head.commit.is_none() {
            self.notify_warning(strings::UNDO_NO_COMMIT, cx);
            return;
        }
        self.run_git_result(
            None,
            |r| r.is_last_commit_merge(),
            |wb, result, window, cx| match result {
                Ok(true) => wb.confirm(
                    strings::UNDO_MERGE,
                    strings::UNDO_MERGE_BUTTON,
                    window,
                    cx,
                    |wb, window, cx| wb.undo_last_commit(window, cx),
                ),
                Ok(false) => wb.undo_last_commit(window, cx),
                Err(err) => wb.present_git_error(err, window, cx),
            },
            window,
            cx,
        );
    }

    pub(crate) fn undo_last_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The repository this undo runs in: when the folder changed before it finished, its
        // message belongs to a repository that is no longer open.
        let generation = self.scm.generation;
        self.run_git_result(
            Some(LocalOp::History),
            |r| r.undo_last_commit(),
            move |wb, result, window, cx| match result {
                Ok(_) if wb.scm.generation != generation => {}
                // `inputBox.value = commit.message`: the raw message, line breaks and all.
                Ok(out) => wb.scm_input_set_value(
                    &out.message,
                    false,
                    crate::scm_input::SetReason::Other,
                    cx,
                ),
                Err(err) => wb.present_git_error(err, window, cx),
            },
            window,
            cx,
        );
    }

    // ---- cherry-pick ----

    pub(crate) fn cherry_pick_entered(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if text.is_empty() {
            return;
        }
        self.run_git_result(
            Some(LocalOp::History),
            move |r| r.cherry_pick(&text),
            |wb, result, window, cx| match result {
                Ok(CherryPickOutcome::Applied) => {}
                Ok(CherryPickOutcome::Empty) => {
                    wb.notify_info(strings::CHERRY_EMPTY, cx);
                }
                Err(err) => wb.present_git_error(err, window, cx),
            },
            window,
            cx,
        );
    }

    // ---- branches ----

    /// `renameBranch`: the name box, starting with the current name.
    fn git_rename_branch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.scm.state().and_then(|s| s.head.name.clone());
        self.run_git_result(
            None,
            |r| r.refs(),
            move |wb, result, window, cx| {
                let existing = result
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|r| r.kind == RefKind::Head)
                    .map(|r| r.name)
                    .collect();
                wb.show_input_box(
                    strings::BRANCH_PLACEHOLDER,
                    BRANCH_NAME_PROMPT,
                    InputPurpose::RenameBranch { existing },
                    window,
                    cx,
                );
                if let Some(name) = current {
                    wb.set_quick_text(&name, cx);
                }
            },
            window,
            cx,
        );
    }

    pub(crate) fn rename_branch_entered(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = sanitize_branch_name(&text, "-");
        if name.is_empty() {
            return;
        }
        let shown = name.clone();
        self.run_git_result(
            Some(LocalOp::History),
            move |r| r.rename_branch(&name),
            move |wb, result, window, cx| match result {
                Ok(()) => {}
                Err(err) => match err.code() {
                    Some(GitErrorCode::InvalidBranchName) => {
                        wb.notify_error(strings::INVALID_BRANCH, cx);
                    }
                    Some(GitErrorCode::BranchAlreadyExists) => {
                        wb.notify_error(strings::branch_exists(&shown), cx);
                    }
                    _ => wb.present_git_error(err, window, cx),
                },
            },
            window,
            cx,
        );
    }

    /// `_deleteBranch`: not fully merged asks whether to delete anyway.
    pub(crate) fn delete_branch_named(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let asked = name.clone();
        self.run_git_result(
            Some(LocalOp::History),
            move |r| r.delete_branch(&name, false),
            move |wb, result, window, cx| match result {
                Ok(()) => {}
                Err(err) if err.code() == Some(GitErrorCode::BranchNotFullyMerged) => wb.confirm(
                    &strings::not_fully_merged(&asked),
                    strings::DELETE_BRANCH_BUTTON,
                    window,
                    cx,
                    move |wb, window, cx| {
                        wb.run_history_shown(move |r| r.delete_branch(&asked, true), window, cx)
                    },
                ),
                Err(err) => wb.present_git_error(err, window, cx),
            },
            window,
            cx,
        );
    }

    /// `deleteRemoteRef` for a remote branch `origin/topic`: the remote is the one whose name
    /// the ref starts with.
    pub(crate) fn delete_remote_branch_named(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_remote(
            RemoteKind::DeleteRef,
            "Deleting",
            move |repo, p| {
                let remotes = repo.remotes()?;
                let remote = remotes
                    .iter()
                    .filter(|r| {
                        name.strip_prefix(r.name.as_str())
                            .is_some_and(|rest| rest.starts_with('/'))
                    })
                    .max_by_key(|r| r.name.len());
                match remote {
                    Some(remote) => {
                        repo.delete_remote_branch(&remote.name, &name[remote.name.len() + 1..], p)
                    }
                    None => Err(ScmError::Io(std::io::Error::other(format!(
                        "No remote of the branch {name}"
                    )))),
                }
            },
            |_, (), _, _| {},
            window,
            cx,
        );
    }
}

/// `HD(stash)`: the commit date in short words, then ` \u{2022} ` and the branch.
fn stash_description(s: &Stash, now: i64) -> Option<String> {
    let mut parts = Vec::new();
    if s.commit_time != 0 {
        parts.push(short_from_now(s.commit_time, now));
    }
    if !s.branch_name.is_empty() {
        parts.push(s.branch_name.clone());
    }
    (!parts.is_empty()).then(|| parts.join(" \u{2022} "))
}

/// The stash picker's rows: `#N: description` with the date, or one "no stashes" row.
fn stash_items(op: StashOp, stashes: &[Stash]) -> Vec<PickItem> {
    if stashes.is_empty() {
        return vec![PickItem::new(strings::NO_STASHES_ROW, PickAction::Nothing)];
    }
    let now = unix_now();
    stashes
        .iter()
        .map(|s| {
            PickItem::new(
                format!("#{}: {}", s.index, s.description),
                PickAction::History(HistoryChoice::Stash {
                    op,
                    index: s.index,
                    description: s.description.clone(),
                }),
            )
            .described(stash_description(s, now))
        })
        .collect()
}

impl Workbench {
    /// Undo Last Commit without its merge check, for a test.
    #[doc(hidden)]
    pub fn undo_last_commit_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.undo_last_commit(window, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stash_is_described_by_its_age_in_short_words_and_its_branch() {
        let stash = |commit_time, branch: &str| Stash {
            index: 0,
            hash: String::new(),
            parents: Vec::new(),
            branch_name: branch.to_string(),
            description: "note".to_string(),
            author_time: commit_time,
            commit_time,
        };
        let now = 1_000_000;
        assert_eq!(
            stash_description(&stash(now - 300, "main"), now).as_deref(),
            Some("5 mins \u{2022} main")
        );
        assert_eq!(
            stash_description(&stash(now - 7200, ""), now).as_deref(),
            Some("2 hrs")
        );
        assert_eq!(
            stash_description(&stash(now - 3, "dev"), now).as_deref(),
            Some("now \u{2022} dev")
        );
    }

    #[test]
    fn the_drop_all_question_has_a_singular_and_a_plural() {
        assert!(strings::DROP_ALL_ONE.contains("There is 1 stash"));
        assert!(strings::drop_all_many(3).contains("There are 3 stashes"));
    }
}
