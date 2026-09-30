//! `git.checkout` (the status bar's branch item) and `git.branch`: VS Code's checkout picker
//! (create a branch, create one from a ref, check out detached, then the branches, remote
//! branches and tags) and its branch name box.
use crate::{
    documents::update_workbench,
    quick_input::{InputPurpose, QuickKind, byte_ranges},
    workbench::Workbench,
};
use gpui::{Context, Window};
use nv_icons::Icon;
use nv_palette::{Glyph, QuickPickItem};
use nv_scm::{Ref, RefKind, sanitize_branch_name};
use nv_workspace::fuzzy::{self, ScoredItem};

pub const CHECKOUT_PLACEHOLDER: &str = "Select a branch or tag to checkout";
pub const DETACHED_PLACEHOLDER: &str = "Select a branch to checkout in detached mode";
pub const BRANCH_FROM_PLACEHOLDER: &str = "Select a ref to create the branch from";
pub const BRANCH_NAME_PROMPT: &str = "Please provide a new branch name";

/// What a checkout picker row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckoutItem {
    CreateBranch,
    CreateBranchFrom,
    CheckoutDetached,
    Ref(Ref),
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
}

pub struct BranchPick {
    pub purpose: PickPurpose,
    pub items: Vec<CheckoutItem>,
    /// Each shown row's item.
    pub rows: Vec<usize>,
}

fn glyph(i: Icon) -> Glyph {
    Glyph {
        font_family: nv_icons::FONT_FAMILY.into(),
        character: i.glyph(),
        size: 16.,
        color: None,
    }
}

impl CheckoutItem {
    /// The label without its icon, the description, and the icon.
    fn parts(&self) -> (String, String, Icon) {
        match self {
            CheckoutItem::CreateBranch => ("Create new branch...".into(), String::new(), Icon::Add),
            CheckoutItem::CreateBranchFrom => {
                ("Create new branch from...".into(), String::new(), Icon::Add)
            }
            CheckoutItem::CheckoutDetached => (
                "Checkout detached...".into(),
                String::new(),
                Icon::DebugDisconnect,
            ),
            CheckoutItem::Ref(r) => {
                let short = r.short_commit().to_string();
                match r.kind {
                    RefKind::Head => (r.name.clone(), short, Icon::GitBranch),
                    RefKind::RemoteHead => (
                        r.name.clone(),
                        format!("Remote branch at {short}"),
                        Icon::Cloud,
                    ),
                    RefKind::Tag => (r.name.clone(), format!("Tag at {short}"), Icon::Tag),
                }
            }
        }
    }

    fn is_action(&self) -> bool {
        !matches!(self, CheckoutItem::Ref(_))
    }
}

/// The separator above a ref kind's first row.
fn group_label(kind: RefKind) -> &'static str {
    match kind {
        RefKind::Head => "branches",
        RefKind::RemoteHead => "remote branches",
        RefKind::Tag => "tags",
    }
}

/// The picker's items: the actions (for a checkout), then the branches, remote branches and
/// tags (most recently committed first within each).
pub fn checkout_items(purpose: PickPurpose, refs: &[Ref]) -> Vec<CheckoutItem> {
    let mut items = Vec::new();
    if purpose == PickPurpose::Checkout {
        items.extend([
            CheckoutItem::CreateBranch,
            CheckoutItem::CreateBranchFrom,
            CheckoutItem::CheckoutDetached,
        ]);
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

/// The rows for `query`: every item with an empty query; else the matching refs, then a
/// blank separator, then the matching actions (VS Code's `_checkout` ordering).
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
            let score = fuzzy::score_item(
                ScoredItem {
                    label: &label,
                    description: "",
                    path: "",
                },
                &prepared,
                true,
            );
            (score.score > 0).then(|| (ix, byte_ranges(&label, &score.label_match)))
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
        let group = match item {
            CheckoutItem::Ref(r) => Some(r.kind),
            _ => None,
        };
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
            icon: Some(glyph(i)),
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
        let Some(repo) = self.scm.repository().cloned() else {
            return;
        };
        let task = cx.background_executor().spawn(async move { repo.refs() });
        cx.spawn_in(window, async move |this, cx| {
            let refs = task.await;
            update_workbench(&this, cx, |wb, window, cx| match refs {
                Ok(refs) => {
                    let placeholder = match purpose {
                        PickPurpose::Checkout => CHECKOUT_PLACEHOLDER,
                        PickPurpose::Detached => DETACHED_PLACEHOLDER,
                        PickPurpose::BranchFrom => BRANCH_FROM_PLACEHOLDER,
                    };
                    let pick = BranchPick {
                        purpose,
                        items: checkout_items(purpose, &refs),
                        rows: Vec::new(),
                    };
                    wb.show_quick(placeholder, QuickKind::Branch(pick), window, cx);
                }
                Err(err) => wb.show_error(err.to_string()),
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
        let Some(item) = pick
            .rows
            .get(row)
            .and_then(|&ix| pick.items.get(ix))
            .cloned()
        else {
            return;
        };
        self.close_quick(window, cx);
        match (purpose, item) {
            (_, CheckoutItem::CreateBranch) => self.prompt_branch_name(None, window, cx),
            (_, CheckoutItem::CreateBranchFrom) => {
                self.pick_ref(PickPurpose::BranchFrom, window, cx)
            }
            (_, CheckoutItem::CheckoutDetached) => self.pick_ref(PickPurpose::Detached, window, cx),
            (PickPurpose::BranchFrom, CheckoutItem::Ref(r)) => {
                self.prompt_branch_name(Some(r.name), window, cx)
            }
            (PickPurpose::Detached, CheckoutItem::Ref(r)) => self.run_git(
                move |repo| repo.checkout_detached(&r.commit),
                |_, _, _| {},
                window,
                cx,
            ),
            (PickPurpose::Checkout, CheckoutItem::Ref(r)) => self.run_git(
                move |repo| match r.kind {
                    // A remote branch checks out the local branch tracking it, else a new one.
                    RefKind::RemoteHead => match repo.tracking_branches(&r.name)?.first() {
                        Some(local) => repo.checkout(local),
                        None => repo.checkout_tracking(&r.name),
                    },
                    RefKind::Head | RefKind::Tag => repo.checkout(&r.name),
                },
                |_, _, _| {},
                window,
                cx,
            ),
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
        let task = cx.background_executor().spawn(async move { repo.refs() });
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
