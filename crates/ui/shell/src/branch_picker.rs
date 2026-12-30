//! `git.checkout` (the status bar's branch item) and `git.branch`: VS Code's checkout picker
//! (create a branch, create one from a ref, check out detached, then the branches, remote
//! branches and tags) and its branch name box. A name typed in the checkout picker is the new
//! branch's name (`_branch(repository, quickPick.value)`).
use crate::{
    documents::update_workbench,
    quick_input::{InputPurpose, QuickKind, byte_ranges},
    workbench::Workbench,
};
use gpui::{Context, PromptLevel, Window};
use nv_icons::Icon;
use nv_palette::{DetailPart, Glyph, QuickPickItem};
use nv_scm::{GitErrorCode, Ref, RefKind, from_now, sanitize_branch_name};
use nv_workspace::fuzzy::{self, ScoredItem};

pub const CHECKOUT_PLACEHOLDER: &str = "Select a branch or tag to checkout";
pub const DETACHED_PLACEHOLDER: &str = "Select a branch to checkout in detached mode";
pub const BRANCH_FROM_PLACEHOLDER: &str = "Select a ref to create the branch from";
pub const MERGE_PLACEHOLDER: &str = "Select a branch or tag to merge from";
pub const REBASE_PLACEHOLDER: &str = "Select a branch to rebase onto";
pub const DELETE_BRANCH_PLACEHOLDER: &str = "Select a branch to delete";
pub const DELETE_REMOTE_BRANCH_PLACEHOLDER: &str = "Select a remote branch to delete";
pub const BRANCH_NAME_PROMPT: &str = "Please provide a new branch name";
pub const DIRTY_CHECKOUT: &str = "Your local changes would be overwritten by checkout.";
pub const STASH_AND_CHECKOUT: &str = "Stash & Checkout";
pub const MIGRATE_CHANGES: &str = "Migrate Changes";
pub const FORCE_CHECKOUT: &str = "Force Checkout";

/// Which run of the checkout picker's checkout this is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckoutStep {
    /// The pick itself: a refusal for local changes asks [`DIRTY_CHECKOUT`].
    Ask,
    /// After Force Checkout's discard or Stash & Checkout's stash.
    Again,
    /// After Migrate Changes' stash: the latest stash is popped once it worked.
    PopLatest,
}

/// What a checkout picker row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckoutItem {
    CreateBranch,
    CreateBranchFrom,
    CheckoutDetached,
    /// `git.branchFrom`'s first row: HEAD, at its short commit.
    Head(String),
    Ref(Ref),
    /// `git.rebase`'s first row: the current branch's upstream (`(upstream)`).
    Upstream(Ref),
}

/// What the picker is choosing a ref for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickPurpose {
    /// `git.checkout`.
    Checkout,
    /// `git.checkoutDetached` (no tags, VS Code's `detached` list).
    Detached,
    /// The start of `git.branchFrom`.
    BranchFrom,
    /// `git.merge`: branches, remote branches and tags, but not the current branch or its
    /// upstream.
    Merge,
    /// `git.rebase`: branches and remote branches, the upstream first.
    Rebase,
    /// `git.deleteBranch`: local branches but the current one.
    DeleteBranch,
    /// `git.deleteRemoteBranch`: remote branches but the current branch's upstream.
    DeleteRemoteBranch,
}

pub struct BranchPick {
    pub purpose: PickPurpose,
    pub items: Vec<CheckoutItem>,
    /// Each shown row's item.
    pub rows: Vec<usize>,
    /// The filter text.
    pub query: String,
    /// For `BranchFrom`: the name typed in the checkout picker, used once a ref is picked.
    pub name: Option<String>,
}

fn glyph(i: Icon) -> Glyph {
    Glyph {
        font_family: nv_icons::FONT_FAMILY.into(),
        character: i.glyph(),
        size: 16.,
        color: None,
        keeps_color: false,
    }
}

impl CheckoutItem {
    /// The label without its icon, the description, and the icon.
    fn parts(&self) -> (String, String, Option<Icon>) {
        match self {
            CheckoutItem::CreateBranch => (
                "Create new branch...".into(),
                String::new(),
                Some(Icon::Add),
            ),
            CheckoutItem::CreateBranchFrom => (
                "Create new branch from...".into(),
                String::new(),
                Some(Icon::Add),
            ),
            CheckoutItem::CheckoutDetached => (
                "Checkout detached...".into(),
                String::new(),
                Some(Icon::DebugDisconnect),
            ),
            CheckoutItem::Head(short) => ("HEAD".into(), short.clone(), None),
            CheckoutItem::Upstream(r) => (r.name.clone(), "(upstream)".into(), Some(Icon::Cloud)),
            CheckoutItem::Ref(r) => {
                let short = r.short_commit().to_string();
                // `git.showReferenceDetails` (default true): the commit's relative date.
                if let Some(d) = &r.details {
                    let icon = match r.kind {
                        RefKind::Head => Icon::GitBranch,
                        RefKind::RemoteHead => Icon::Cloud,
                        RefKind::Tag => Icon::Tag,
                    };
                    return (r.name.clone(), from_now(d.date, unix_now()), Some(icon));
                }
                match r.kind {
                    RefKind::Head => (r.name.clone(), short, Some(Icon::GitBranch)),
                    RefKind::RemoteHead => (
                        r.name.clone(),
                        format!("Remote branch at {short}"),
                        Some(Icon::Cloud),
                    ),
                    RefKind::Tag => (r.name.clone(), format!("Tag at {short}"), Some(Icon::Tag)),
                }
            }
        }
    }

    /// A branch's description with its upstream counts (VS Code's `BranchItem`):
    /// `{behind}↓ {ahead}↑`, then the date after a `circle-small-filled` codicon; `None` for
    /// the plain-text descriptions of [`Self::parts`].
    fn description_parts(&self) -> Option<Vec<DetailPart>> {
        let CheckoutItem::Ref(r) = self else {
            return None;
        };
        let track = r.upstream?;
        let mut parts = vec![DetailPart::Text(format!(
            "{}\u{2193} {}\u{2191}",
            track.behind, track.ahead
        ))];
        if let Some(d) = &r.details {
            parts.push(DetailPart::Glyph(glyph(Icon::CircleSmallFilled)));
            parts.push(DetailPart::Text(from_now(d.date, unix_now())));
        }
        Some(parts)
    }

    /// A ref's second line: `author $(circle-small-filled) hash $(circle-small-filled)
    /// subject`.
    fn detail(&self) -> Option<Vec<DetailPart>> {
        let CheckoutItem::Ref(r) = self else {
            return None;
        };
        let d = r.details.as_ref()?;
        let dot = || DetailPart::Glyph(glyph(Icon::CircleSmallFilled));
        Some(vec![
            DetailPart::Text(d.author.clone()),
            dot(),
            DetailPart::Text(r.short_commit().to_string()),
            dot(),
            DetailPart::Text(d.subject.clone()),
        ])
    }

    /// The checkout picker's actions, which a filtered list puts after the refs.
    fn is_action(&self) -> bool {
        matches!(
            self,
            CheckoutItem::CreateBranch
                | CheckoutItem::CreateBranchFrom
                | CheckoutItem::CheckoutDetached
        )
    }

    /// Shown whatever the filter (VS Code's `alwaysShow`): the actions and HEAD.
    fn always_shown(&self) -> bool {
        !matches!(self, CheckoutItem::Ref(_) | CheckoutItem::Upstream(_))
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// The separator above a ref kind's first row.
fn group_label(kind: RefKind) -> &'static str {
    match kind {
        RefKind::Head => "branches",
        RefKind::RemoteHead => "remote branches",
        RefKind::Tag => "tags",
    }
}

/// The picker's items: the actions (for a checkout) or HEAD at `head` (for a branch's start),
/// then the branches, remote branches and tags (most recently committed first within each).
pub fn checkout_items(purpose: PickPurpose, refs: &[Ref], head: &str) -> Vec<CheckoutItem> {
    let mut items = Vec::new();
    match purpose {
        PickPurpose::Checkout => items.extend([
            CheckoutItem::CreateBranch,
            CheckoutItem::CreateBranchFrom,
            CheckoutItem::CheckoutDetached,
        ]),
        // `git.commitShortHashLength`: 7.
        PickPurpose::BranchFrom => items.push(CheckoutItem::Head(head.chars().take(7).collect())),
        PickPurpose::Detached
        | PickPurpose::Merge
        | PickPurpose::Rebase
        | PickPurpose::DeleteBranch
        | PickPurpose::DeleteRemoteBranch => {}
    }
    for kind in [RefKind::Head, RefKind::RemoteHead, RefKind::Tag] {
        if purpose == PickPurpose::Detached && kind == RefKind::Tag {
            continue;
        }
        items.extend(
            refs.iter()
                .filter(|r| r.kind == kind)
                .cloned()
                .map(CheckoutItem::Ref),
        );
    }
    items
}

/// The items of the history pickers (`ro.processRefs`): the refs of the kinds the purpose lists,
/// without the names in `skip` (the current branch and its upstream), and for a rebase the
/// `upstream` ref first.
pub fn history_items(
    purpose: PickPurpose,
    refs: &[Ref],
    skip: &[String],
    upstream: Option<&str>,
) -> Vec<CheckoutItem> {
    let kinds: &[RefKind] = match purpose {
        PickPurpose::Merge => &[RefKind::Head, RefKind::RemoteHead, RefKind::Tag],
        PickPurpose::Rebase => &[RefKind::Head, RefKind::RemoteHead],
        PickPurpose::DeleteBranch => &[RefKind::Head],
        PickPurpose::DeleteRemoteBranch => &[RefKind::RemoteHead],
        _ => &[],
    };
    let mut items = Vec::new();
    if purpose == PickPurpose::Rebase
        && let Some(up) = upstream
        && let Some(r) = refs
            .iter()
            .find(|r| r.kind == RefKind::RemoteHead && r.name == up)
    {
        items.push(CheckoutItem::Upstream(r.clone()));
    }
    for &kind in kinds {
        items.extend(
            refs.iter()
                .filter(|r| r.kind == kind && !skip.contains(&r.name))
                .cloned()
                .map(CheckoutItem::Ref),
        );
    }
    items
}

/// The rows for `query`: every item with an empty query; else the matching refs, then a
/// blank separator, then every action (VS Code's `_checkout` ordering; the actions and HEAD
/// are `alwaysShow`).
pub fn checkout_rows(items: &[CheckoutItem], query: &str) -> (Vec<QuickPickItem>, Vec<usize>) {
    let prepared = fuzzy::prepare_query(query);
    let scored: Vec<(usize, Vec<std::ops::Range<usize>>)> = items
        .iter()
        .enumerate()
        .filter_map(|(ix, item)| {
            let (label, _, _) = item.parts();
            if prepared.is_empty() {
                return Some((ix, Vec::new()));
            }
            let shown = item.always_shown().then(|| (ix, Vec::new()));
            let score = fuzzy::score_item(
                ScoredItem {
                    label: &label,
                    description: "",
                    path: "",
                },
                &prepared,
                true,
            );
            (score.score > 0)
                .then(|| (ix, byte_ranges(&label, &score.label_match)))
                .or(shown)
        })
        .collect();
    let order: Vec<&(usize, Vec<std::ops::Range<usize>>)> = if prepared.is_empty() {
        scored.iter().collect()
    } else {
        let refs = scored.iter().filter(|(ix, _)| !items[*ix].is_action());
        let actions = scored.iter().filter(|(ix, _)| items[*ix].is_action());
        refs.chain(actions).collect()
    };
    let mut out = Vec::new();
    let mut rows = Vec::new();
    let mut last: Option<Option<RefKind>> = None;
    for (ix, highlights) in order {
        let item = &items[*ix];
        let (label, description, i) = item.parts();
        let description_parts = item.description_parts();
        // The text of a description with codicons, for reading it out.
        let description = match &description_parts {
            Some(parts) => parts
                .iter()
                .filter_map(|p| match p {
                    DetailPart::Text(t) => Some(t.as_str()),
                    DetailPart::Glyph(_) => None,
                })
                .collect::<Vec<_>>()
                .join(" "),
            None => description,
        };
        let group = match item {
            CheckoutItem::Ref(r) => Some(r.kind),
            _ => None,
        };
        // HEAD, like the actions, has no group; only actions after refs get the blank line.
        let separator = match (last, group) {
            (Some(prev), g) if prev == g => None,
            (_, Some(kind)) => Some(group_label(kind).to_string()),
            // The actions after the refs of a filtered list.
            (Some(_), None) => Some(String::new()),
            (None, None) => None,
        };
        last = Some(group);
        out.push(QuickPickItem {
            label,
            label_highlights: highlights.clone(),
            description: (!description.is_empty()).then_some(description),
            description_parts,
            icon: i.map(glyph),
            detail: item.detail(),
            separator,
            ..QuickPickItem::default()
        });
        rows.push(*ix);
    }
    (out, rows)
}

impl Workbench {
    /// `git.checkout`, `git.checkoutDetached` and `git.branchFrom`: read the refs, then pick.
    pub fn pick_ref(&mut self, purpose: PickPurpose, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_ref_named(purpose, None, window, cx);
    }

    /// [`Self::pick_ref`]; for `BranchFrom`, `name` is the new branch's name when one was
    /// typed in the checkout picker.
    fn pick_ref_named(
        &mut self,
        purpose: PickPurpose,
        name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(repo) = self.scm.repository().cloned() else {
            return;
        };
        let scope = self.git_log_scope();
        let task = cx.background_executor().spawn(async move {
            scope.run(|| {
                let head = repo.head().ok().and_then(|h| h.commit).unwrap_or_default();
                // The current branch and its upstream are left out of the history pickers.
                let mut skip = Vec::new();
                let mut upstream = None;
                if let Ok(info) = repo.branch_info() {
                    skip.extend(info.name);
                    if let Some(up) = info.upstream {
                        let name = format!("{}/{}", up.remote, up.name);
                        skip.push(name.clone());
                        upstream = Some(name);
                    }
                }
                repo.refs().map(|refs| (refs, head, skip, upstream))
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let refs = task.await;
            update_workbench(&this, cx, |wb, window, cx| match refs {
                Ok((mut refs, head, skip, upstream)) => {
                    // VS Code reads the details (and the upstream counts) only with
                    // `git.showReferenceDetails`.
                    if !wb.settings.settings().git.show_reference_details {
                        for r in &mut refs {
                            r.details = None;
                            r.upstream = None;
                        }
                    }
                    let placeholder = match purpose {
                        PickPurpose::Checkout => CHECKOUT_PLACEHOLDER,
                        PickPurpose::Detached => DETACHED_PLACEHOLDER,
                        PickPurpose::BranchFrom => BRANCH_FROM_PLACEHOLDER,
                        PickPurpose::Merge => MERGE_PLACEHOLDER,
                        PickPurpose::Rebase => REBASE_PLACEHOLDER,
                        PickPurpose::DeleteBranch => DELETE_BRANCH_PLACEHOLDER,
                        PickPurpose::DeleteRemoteBranch => DELETE_REMOTE_BRANCH_PLACEHOLDER,
                    };
                    let items = match purpose {
                        PickPurpose::Merge
                        | PickPurpose::Rebase
                        | PickPurpose::DeleteBranch
                        | PickPurpose::DeleteRemoteBranch => {
                            history_items(purpose, &refs, &skip, upstream.as_deref())
                        }
                        _ => checkout_items(purpose, &refs, &head),
                    };
                    let pick = BranchPick {
                        purpose,
                        items,
                        rows: Vec::new(),
                        query: String::new(),
                        name,
                    };
                    wb.show_quick(placeholder, QuickKind::Branch(pick), window, cx);
                }
                Err(err) => wb.present_git_error(err, window, cx),
            })
            .await;
        })
        .detach();
    }

    pub(crate) fn refresh_branch_pick(&mut self, query: &str, cx: &mut Context<Self>) {
        let Some(QuickKind::Branch(pick)) = self.quick.as_ref().map(|q| &q.kind) else {
            return;
        };
        let (items, rows) = checkout_rows(&pick.items, query);
        let picker = self.quick.as_ref().map(|q| q.picker.clone());
        if let Some(QuickKind::Branch(pick)) = self.quick.as_mut().map(|q| &mut q.kind) {
            pick.rows = rows;
            pick.query = query.to_string();
        }
        if let Some(picker) = picker {
            picker.update(cx, |p, cx| p.set_items(items, Some(0), cx));
        }
    }

    pub(crate) fn accept_branch_row(
        &mut self,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(QuickKind::Branch(pick)) = self.quick.as_ref().map(|q| &q.kind) else {
            return;
        };
        let purpose = pick.purpose;
        let typed = Some(pick.query.clone()).filter(|q| !q.is_empty());
        let name = pick.name.clone();
        let Some(item) = pick
            .rows
            .get(row)
            .and_then(|&ix| pick.items.get(ix))
            .cloned()
        else {
            return;
        };
        self.close_quick(window, cx);
        // The history pickers' rows are refs (and the rebase upstream); the name is what runs.
        if matches!(
            purpose,
            PickPurpose::Merge
                | PickPurpose::Rebase
                | PickPurpose::DeleteBranch
                | PickPurpose::DeleteRemoteBranch
        ) {
            let (CheckoutItem::Ref(r) | CheckoutItem::Upstream(r)) = item else {
                return;
            };
            return match purpose {
                PickPurpose::Merge => self.merge_ref(r.name, window, cx),
                PickPurpose::Rebase => self.rebase_onto(r.name, window, cx),
                PickPurpose::DeleteBranch => self.delete_branch_named(r.name, window, cx),
                _ => self.delete_remote_branch_named(r.name, window, cx),
            };
        }
        match (purpose, item) {
            (_, CheckoutItem::CreateBranch) => self.name_branch(typed, None, window, cx),
            (_, CheckoutItem::CreateBranchFrom) => {
                self.pick_ref_named(PickPurpose::BranchFrom, typed, window, cx)
            }
            (_, CheckoutItem::CheckoutDetached) => self.pick_ref(PickPurpose::Detached, window, cx),
            (_, CheckoutItem::Upstream(_)) => {}
            (_, CheckoutItem::Head(_)) => self.name_branch(name, Some("HEAD".into()), window, cx),
            (PickPurpose::BranchFrom, CheckoutItem::Ref(r)) => {
                self.name_branch(name, Some(r.name), window, cx)
            }
            (PickPurpose::Detached, CheckoutItem::Ref(r)) => self.run_git(
                move |repo| repo.checkout_detached(&r.commit),
                |_, _, _| {},
                window,
                cx,
            ),
            (PickPurpose::Checkout, CheckoutItem::Ref(r)) => {
                self.checkout_picked(r, CheckoutStep::Ask, window, cx)
            }
            // The history pickers ran above.
            (_, CheckoutItem::Ref(_)) => {}
        }
    }

    /// The checkout picker's `m.run(e,t)` and what its catch does (GE 657285, VS Code
    /// 1.143.0): the first refusal for local changes ([`CheckoutStep::Ask`]) asks
    /// [`DIRTY_CHECKOUT`]; any other error, and every error of a run after the question, goes
    /// to createCommand's table ([`present_git_error`](Workbench::present_git_error)).
    pub(crate) fn checkout_picked(
        &mut self,
        r: Ref,
        step: CheckoutStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = r.clone();
        self.run_git_result(
            Some(crate::scm_sync::LocalOp::Checkout),
            move |repo| match target.kind {
                // A remote branch checks out the local branch tracking it, else a new one.
                RefKind::RemoteHead => match repo.tracking_branches(&target.name)?.first() {
                    Some(local) => repo.checkout(local),
                    None => repo.checkout_tracking(&target.name),
                },
                RefKind::Head | RefKind::Tag => repo.checkout(&target.name),
            },
            move |wb, result, window, cx| match result {
                // Migrate Changes: `stashPopLatest` once the checkout worked.
                Ok(()) if step == CheckoutStep::PopLatest => wb.stash_pop_latest(window, cx),
                Ok(()) => {}
                Err(err)
                    if step == CheckoutStep::Ask
                        && err.code() == Some(GitErrorCode::DirtyWorkTree) =>
                {
                    wb.ask_dirty_checkout(r, window, cx)
                }
                Err(err) => wb.present_git_error(err, window, cx),
            },
            window,
            cx,
        );
    }

    /// `showWarningMessage(DIRTY_CHECKOUT, {modal:true}, Stash & Checkout, Migrate Changes,
    /// Force Checkout)` (GE 657285):
    /// - Force Checkout: `cleanAll` (the working tree group through the discard question),
    ///   then the checkout again, whether or not the discard was confirmed;
    /// - Stash & Checkout: `_stash(repository, true)` (`stash push -u`, the message box),
    ///   then the checkout; the stash stays;
    /// - Migrate Changes: the same, then `stashPopLatest`.
    fn ask_dirty_checkout(&mut self, r: Ref, window: &mut Window, cx: &mut Context<Self>) {
        self.ask(
            PromptLevel::Warning,
            DIRTY_CHECKOUT,
            &[
                STASH_AND_CHECKOUT,
                MIGRATE_CHANGES,
                FORCE_CHECKOUT,
                "Cancel",
            ],
            window,
            cx,
            move |wb, ix, window, cx| match ix {
                0 | 1 => wb.stash_before_checkout(
                    crate::git_history::StashThen {
                        target: r,
                        pop: ix == 1,
                    },
                    window,
                    cx,
                ),
                2 => wb.discard_all_then(
                    Box::new(move |wb, window, cx| {
                        wb.checkout_picked(r, CheckoutStep::Again, window, cx)
                    }),
                    window,
                    cx,
                ),
                _ => {}
            },
        );
    }

    /// A branch named `name` from `from`, or with no name the branch name box
    /// (`promptForBranchName` returns a given name, sanitized, without asking).
    fn name_branch(
        &mut self,
        name: Option<String>,
        from: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match name {
            Some(name) => self.create_branch(name, from, window, cx),
            None => self.prompt_branch_name(from, window, cx),
        }
    }

    /// `git.branch`: the branch name box, starting from `from` (else HEAD). The local
    /// branches are read first, to say when a name is taken.
    pub fn prompt_branch_name(
        &mut self,
        from: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(repo) = self.scm.repository().cloned() else {
            return;
        };
        let scope = self.git_log_scope();
        let task = cx
            .background_executor()
            .spawn(async move { scope.run(|| repo.refs()) });
        cx.spawn_in(window, async move |this, cx| {
            let refs = task.await;
            update_workbench(&this, cx, |wb, window, cx| {
                let existing = refs
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|r| r.kind == RefKind::Head)
                    .map(|r| r.name)
                    .collect();
                wb.show_input_box(
                    "Branch name",
                    BRANCH_NAME_PROMPT,
                    InputPurpose::BranchName { from, existing },
                    window,
                    cx,
                );
            })
            .await;
        })
        .detach();
    }
}

/// The branch name box's message for `text` (VS Code's validation), else the prompt.
pub fn branch_name_message(text: &str, existing: &[String]) -> String {
    let name = sanitize_branch_name(text, "-");
    if existing.contains(&name) {
        format!("Branch \"{name}\" already exists")
    } else if !name.is_empty() && name != text {
        format!("The new branch will be \"{name}\"")
    } else {
        format!("{BRANCH_NAME_PROMPT} (Press 'Enter' to confirm or 'Escape' to cancel)")
    }
}

impl Workbench {
    /// Enter in the branch name box: `git checkout -q -b <name> --no-track [from]`.
    pub(crate) fn create_branch(
        &mut self,
        text: String,
        from: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = sanitize_branch_name(&text, "-");
        if name.is_empty() {
            return;
        }
        self.run_git(
            move |repo| repo.create_branch(&name, from.as_deref()),
            |_, _, _| {},
            window,
            cx,
        );
    }
}
