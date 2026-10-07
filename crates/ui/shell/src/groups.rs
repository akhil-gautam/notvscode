//! Editor group commands: split, focus a group by index or direction, move editors within
//! and between groups, close groups and their editors (all, others, to the right), keep
//! (pin) a preview editor, and open an editor by its tab index. VS Code ids and titles.
use crate::{
    commands::meta,
    documents::{CloseOrder, DocId},
    globals::AppHandler,
    workbench::Workbench,
};
use gpui::{Context, Window};
use nv_command::{Args, Registry};
use nv_keymap::ContextKeys;
use std::rc::Rc;

/// Ordinals of `workbench.action.focus{…}EditorGroup` (Cmd+1…Cmd+8).
pub const GROUP_ORDINALS: [&str; 8] = [
    "First", "Second", "Third", "Fourth", "Fifth", "Sixth", "Seventh", "Eighth",
];

/// Group context keys the keymap reads (`cmd+w` closes an empty group).
pub fn write_group_context(wb: &Workbench, ctx: &mut ContextKeys) {
    // VS Code `editorIsOpen`: some group shows an editor.
    ctx.set_bool(
        "editorIsOpen",
        wb.groups.groups().iter().any(|g| !g.is_empty()),
    );
    ctx.set_bool(
        "activeEditorGroupEmpty",
        wb.groups.active_group().is_empty(),
    );
    ctx.set_bool("multipleEditorGroups", wb.groups.len() > 1);
    let group = wb.groups.active_group();
    ctx.set_bool(
        "activeEditorIsPinned",
        group.active_index().is_some_and(|i| group.is_sticky(i)),
    );
}

/// A step to a neighbouring group.
#[derive(Clone, Copy)]
enum GroupStep {
    /// Next / previous: wraps around.
    Wrap(isize),
    /// Left / right: stops at the ends.
    Clamp(isize),
}

impl GroupStep {
    fn from(self, at: usize, groups: usize) -> usize {
        let (at, n) = (at as isize, groups as isize);
        let target = match self {
            GroupStep::Wrap(d) => (at + d).rem_euclid(n),
            GroupStep::Clamp(d) => (at + d).clamp(0, n - 1),
        };
        target as usize
    }
}

fn register(
    reg: &mut Registry<AppHandler>,
    id: &'static str,
    title: &'static str,
    f: impl Fn(&mut Workbench, &mut Window, &mut Context<Workbench>) + Copy + 'static,
) {
    crate::commands::register_on_workbench(reg, id, title, Some("View"), f);
}

/// The editor a tab-menu command acts on: the tab right-clicked (`{"group": index, "doc":
/// id}`, VS Code's `getActionsContext` `{groupId, editorIndex}`), or the active editor of the
/// active group when no tab is named.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub group: usize,
    /// `None` in an empty group.
    pub doc: Option<DocId>,
}

/// The args a command gets from the menu of tab `doc` of group `group`.
pub fn target_args(group: usize, doc: DocId) -> Args {
    Args(serde_json::json!({ "group": group, "doc": doc }))
}

impl Workbench {
    /// The editor `args` name, the active one without any, nothing if the named tab has gone.
    pub fn editor_target(&self, args: &Args) -> Option<Target> {
        match (args.get::<usize>("group"), args.get::<DocId>("doc")) {
            (Some(group), Some(doc)) => self
                .groups
                .groups()
                .get(group)
                .filter(|g| g.contains(doc))
                .map(|_| Target {
                    group,
                    doc: Some(doc),
                }),
            _ => Some(Target {
                group: self.groups.active_index(),
                doc: self.groups.active_doc(),
            }),
        }
    }
}

/// Registers a command that acts on the tab `args` name ([`Target`]).
pub(crate) fn register_targeted(
    reg: &mut Registry<AppHandler>,
    meta: nv_command::CommandMeta,
    f: impl Fn(&mut Workbench, Target, &mut Window, &mut Context<Workbench>) + Copy + 'static,
) {
    reg.register(
        meta,
        Rc::new(move |args: &Args, _window, cx| {
            let args = args.clone();
            Workbench::update_active(cx, move |wb, w, cx| {
                if let Some(target) = wb.editor_target(&args) {
                    f(wb, target, w, cx)
                }
            })
        }),
    )
    .expect("unique");
}

pub fn register_group_commands(reg: &mut Registry<AppHandler>) {
    register_targeted(
        reg,
        meta("workbench.action.splitEditor", "Split Editor", "View"),
        |wb, target, w, cx| wb.split_target(target, false, w, cx),
    );
    register_targeted(
        reg,
        meta(
            "workbench.action.splitEditorRight",
            "Split Editor Right",
            "View",
        ),
        |wb, target, w, cx| wb.split_target(target, false, w, cx),
    );
    register_targeted(
        reg,
        meta(
            "workbench.action.splitEditorLeft",
            "Split Editor Left",
            "View",
        ),
        |wb, target, w, cx| wb.split_target(target, true, w, cx),
    );
    register_targeted(
        reg,
        meta(
            "workbench.action.moveEditorToLeftGroup",
            "Move Editor into Left Group",
            "View",
        ),
        |wb, target, w, cx| wb.move_target_sideways(target, false, w, cx),
    );
    register_targeted(
        reg,
        meta(
            "workbench.action.moveEditorToRightGroup",
            "Move Editor into Right Group",
            "View",
        ),
        |wb, target, w, cx| wb.move_target_sideways(target, true, w, cx),
    );
    const FOCUS_IDS: [&str; 8] = [
        "workbench.action.focusFirstEditorGroup",
        "workbench.action.focusSecondEditorGroup",
        "workbench.action.focusThirdEditorGroup",
        "workbench.action.focusFourthEditorGroup",
        "workbench.action.focusFifthEditorGroup",
        "workbench.action.focusSixthEditorGroup",
        "workbench.action.focusSeventhEditorGroup",
        "workbench.action.focusEighthEditorGroup",
    ];
    const FOCUS_TITLES: [&str; 8] = [
        "Focus First Editor Group",
        "Focus Second Editor Group",
        "Focus Third Editor Group",
        "Focus Fourth Editor Group",
        "Focus Fifth Editor Group",
        "Focus Sixth Editor Group",
        "Focus Seventh Editor Group",
        "Focus Eighth Editor Group",
    ];
    for (ix, (id, title)) in FOCUS_IDS.into_iter().zip(FOCUS_TITLES).enumerate() {
        reg.register(
            meta(id, title, "View"),
            Rc::new(move |_, _window, cx| {
                Workbench::update_active(cx, move |wb, w, cx| wb.focus_group(ix, w, cx))
            }),
        )
        .expect("unique");
    }
    register(
        reg,
        "workbench.action.focusLastEditorGroup",
        "Focus Last Editor Group",
        |wb, w, cx| wb.focus_group(wb.groups.len() - 1, w, cx),
    );
    for (id, title, step) in [
        (
            "workbench.action.focusNextGroup",
            "Focus Next Editor Group",
            GroupStep::Wrap(1),
        ),
        (
            "workbench.action.focusPreviousGroup",
            "Focus Previous Editor Group",
            GroupStep::Wrap(-1),
        ),
        (
            "workbench.action.focusRightGroup",
            "Focus Right Editor Group",
            GroupStep::Clamp(1),
        ),
        (
            "workbench.action.focusLeftGroup",
            "Focus Left Editor Group",
            GroupStep::Clamp(-1),
        ),
    ] {
        reg.register(
            meta(id, title, "View"),
            Rc::new(move |_, _window, cx| {
                Workbench::update_active(cx, move |wb, w, cx| {
                    let target = step.from(wb.groups.active_index(), wb.groups.len());
                    wb.focus_group(target, w, cx)
                })
            }),
        )
        .expect("unique");
    }
    register(
        reg,
        "workbench.action.moveEditorToNextGroup",
        "Move Editor into Next Group",
        |wb, w, cx| {
            wb.groups.move_active_to_next_group();
            wb.focus_active_editor(w, cx)
        },
    );
    register(
        reg,
        "workbench.action.moveEditorToPreviousGroup",
        "Move Editor into Previous Group",
        |wb, w, cx| {
            let at = wb.groups.active_index();
            if at > 0 {
                wb.move_active_to_group(at - 1, w, cx)
            }
        },
    );
    register(
        reg,
        "workbench.action.moveEditorToFirstGroup",
        "Move Editor into First Group",
        |wb, w, cx| wb.move_active_to_group(0, w, cx),
    );
    register(
        reg,
        "workbench.action.moveEditorToLastGroup",
        "Move Editor into Last Group",
        |wb, w, cx| wb.move_active_to_group(wb.groups.len() - 1, w, cx),
    );
    for (id, title, delta) in [
        (
            "workbench.action.moveEditorLeftInGroup",
            "Move Editor Left",
            -1isize,
        ),
        (
            "workbench.action.moveEditorRightInGroup",
            "Move Editor Right",
            1,
        ),
    ] {
        reg.register(
            meta(id, title, "View"),
            Rc::new(move |_, _window, cx| {
                Workbench::update_active(cx, move |wb, w, cx| {
                    let g = wb.groups.active_index();
                    let group = wb.groups.active_group();
                    let (Some(at), n) = (group.active_index(), group.tabs().len()) else {
                        return;
                    };
                    let to = (at as isize + delta).clamp(0, n as isize - 1) as usize;
                    wb.groups.move_tab(g, at, to);
                    wb.focus_active_editor(w, cx)
                })
            }),
        )
        .expect("unique");
    }
    register(
        reg,
        "workbench.action.closeGroup",
        "Close Group",
        |wb, w, cx| wb.close_group(wb.groups.active_index(), w, cx),
    );
    register(
        reg,
        "workbench.action.closeEditorsAndGroup",
        "Close Editor Group",
        |wb, w, cx| wb.close_group(wb.groups.active_index(), w, cx),
    );
    register_targeted(
        reg,
        meta(
            "workbench.action.closeEditorsInGroup",
            "Close All Editors in Group",
            "View",
        ),
        |wb, target, w, cx| {
            let docs = wb.unpinned_docs(target.group);
            let docs = wb.most_recently_used(target.group, docs);
            wb.close_docs(target.group, docs, w, cx)
        },
    );
    register_targeted(
        reg,
        meta(
            "workbench.action.closeUnmodifiedEditors",
            "Close Saved Editors in Group",
            "View",
        ),
        |wb, target, w, cx| {
            let docs = wb
                .unpinned_docs(target.group)
                .into_iter()
                .filter(|d| wb.doc(*d).is_some_and(|doc| !doc.is_dirty(cx)))
                .collect();
            let docs = wb.most_recently_used(target.group, docs);
            wb.close_docs_in(target.group, docs, CloseOrder::Recent, w, cx)
        },
    );
    // Both pin the editor they keep, as VS Code does.
    register_targeted(
        reg,
        meta(
            "workbench.action.closeOtherEditors",
            "Close Other Editors in Group",
            "View",
        ),
        |wb, target, w, cx| {
            let Some(keep) = target.doc else { return };
            wb.groups.pin(keep);
            let docs = wb
                .unpinned_docs(target.group)
                .into_iter()
                .filter(|d| *d != keep)
                .collect();
            let docs = wb.most_recently_used(target.group, docs);
            wb.close_docs_in(target.group, docs, CloseOrder::Recent, w, cx)
        },
    );
    register_targeted(
        reg,
        meta(
            "workbench.action.closeEditorsToTheRight",
            "Close Editors to the Right in Group",
            "View",
        ),
        |wb, target, w, cx| {
            let Some(keep) = target.doc else { return };
            let Some(at) = wb
                .groups
                .groups()
                .get(target.group)
                .and_then(|g| g.index_of(keep))
            else {
                return;
            };
            wb.groups.pin(keep);
            let docs = wb
                .unpinned_docs(target.group)
                .into_iter()
                .filter(|d| {
                    wb.groups
                        .groups()
                        .get(target.group)
                        .and_then(|g| g.index_of(*d))
                        > Some(at)
                })
                .collect();
            wb.close_docs(target.group, docs, w, cx)
        },
    );
    // `closeEditors({direction: LEFT, except, excludeSticky: true})`: the tabs left of the
    // target, pinned ones and the target itself stay. Palette only; it does not pin.
    register_targeted(
        reg,
        meta(
            "workbench.action.closeEditorsToTheLeft",
            "Close Editors to the Left in Group",
            "View",
        ),
        |wb, target, w, cx| {
            let Some(keep) = target.doc else { return };
            let Some(at) = wb
                .groups
                .groups()
                .get(target.group)
                .and_then(|g| g.index_of(keep))
            else {
                return;
            };
            let docs = wb
                .unpinned_docs(target.group)
                .into_iter()
                .filter(|d| {
                    wb.groups
                        .groups()
                        .get(target.group)
                        .and_then(|g| g.index_of(*d))
                        < Some(at)
                })
                .collect();
            wb.close_docs(target.group, docs, w, cx)
        },
    );
    // The `closeActiveEditor` handler with `forceCloseSticky`: a pinned tab closes too.
    register_targeted(
        reg,
        meta(
            "workbench.action.closeActivePinnedEditor",
            "Close Pinned Editor",
            "View",
        ),
        |wb, target, w, cx| wb.close_editor_command(target, false, w, cx),
    );
    register(
        reg,
        "workbench.action.closeAllEditors",
        "Close All Editors",
        |wb, w, cx| wb.close_all_editors(w, cx),
    );
    register_targeted(
        reg,
        meta("workbench.action.pinEditor", "Pin Editor", "View"),
        |wb, target, _, cx| {
            if let Some(doc) = target.doc {
                wb.groups.stick(target.group, doc);
                wb.reveal_active_tab();
                cx.notify();
            }
        },
    );
    register_targeted(
        reg,
        meta("workbench.action.unpinEditor", "Unpin Editor", "View"),
        |wb, target, _, cx| {
            if let Some(doc) = target.doc {
                wb.groups.unstick(target.group, doc);
                cx.notify();
            }
        },
    );
    register_targeted(
        reg,
        meta("workbench.action.keepEditor", "Keep Editor", "View"),
        |wb, target, _, cx| {
            if let Some(doc) = target.doc {
                wb.groups.pin(doc);
                cx.notify();
            }
        },
    );
    register(
        reg,
        "workbench.action.firstEditorInGroup",
        "Open First Editor in Group",
        |wb, w, cx| wb.open_editor_at_index(0, w, cx),
    );
    register(
        reg,
        "workbench.action.lastEditorInGroup",
        "Open Last Editor in Group",
        |wb, w, cx| {
            let n = wb.groups.active_group().tabs().len();
            if n > 0 {
                wb.open_editor_at_index(n - 1, w, cx)
            }
        },
    );
    const AT_INDEX: [&str; 9] = [
        "workbench.action.openEditorAtIndex1",
        "workbench.action.openEditorAtIndex2",
        "workbench.action.openEditorAtIndex3",
        "workbench.action.openEditorAtIndex4",
        "workbench.action.openEditorAtIndex5",
        "workbench.action.openEditorAtIndex6",
        "workbench.action.openEditorAtIndex7",
        "workbench.action.openEditorAtIndex8",
        "workbench.action.openEditorAtIndex9",
    ];
    for (ix, id) in AT_INDEX.into_iter().enumerate() {
        reg.register(
            meta(id, "Open Editor at Index", "View"),
            Rc::new(move |_, _window, cx| {
                Workbench::update_active(cx, move |wb, w, cx| wb.open_editor_at_index(ix, w, cx))
            }),
        )
        .expect("unique");
    }
    register(
        reg,
        "workbench.action.evenEditorWidths",
        "Reset Editor Group Sizes",
        |wb, _, cx| {
            wb.groups.even_sizes();
            cx.notify();
        },
    );
}

impl Workbench {
    /// The documents of group `group` that are not pinned, in tab order: what the Close
    /// Others / Close Saved / Close to the Right / Close All commands may close (VS Code
    /// closes with `excludeSticky`).
    pub fn unpinned_docs(&self, group: usize) -> Vec<DocId> {
        self.groups
            .groups()
            .get(group)
            .map(|g| {
                g.tabs()
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| !g.is_sticky(*i))
                    .map(|(_, t)| t.doc)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// `docs` of `group` most recently active first, the order VS Code asks about unsaved
    /// editors in for Close Others, Close All and Close Saved (`doGetEditorsToClose` uses
    /// `MOST_RECENTLY_ACTIVE`; only Close to the Right goes by position). Tabs the group
    /// never activated come last, in tab order.
    fn most_recently_used(&self, group: usize, docs: Vec<DocId>) -> Vec<DocId> {
        let Some(g) = self.groups.groups().get(group) else {
            return docs;
        };
        let mut docs = docs;
        // `sort_by_key` is stable: the tab order breaks ties.
        docs.sort_by_key(|d| g.mru().iter().position(|m| m == d).unwrap_or(usize::MAX));
        docs
    }

    /// Whether `doc` has one view only (a diff or a pane tab): a split moves it, as it
    /// cannot be drawn in two groups.
    fn has_single_view(&self, doc: DocId) -> bool {
        self.doc(doc)
            .is_some_and(|d| d.diff.is_some() || d.pane.is_some())
    }

    /// Split with the tab `target`'s editor: a new group right of its group, or left, shows it
    /// too (VS Code copies the editor; the source group keeps all its tabs and its active
    /// one). A diff or pane tab moves instead.
    fn split_target(&mut self, target: Target, left: bool, w: &mut Window, cx: &mut Context<Self>) {
        match target.doc {
            Some(doc) => {
                let split = if self.has_single_view(doc) {
                    self.groups.split_doc(target.group, doc, !left)
                } else {
                    self.groups.split_doc_copy(target.group, doc, !left)
                };
                if split.is_some() {
                    self.focus_active_editor(w, cx);
                }
            }
            None if left => {
                match self
                    .groups
                    .active_doc()
                    .filter(|d| self.has_single_view(*d))
                {
                    Some(_) => self.groups.split_left_moving(),
                    None => self.groups.split_left(),
                };
                self.focus_active_editor(w, cx);
            }
            None => self.split_editor(w, cx),
        }
    }

    /// Move the editor of `target` into the group on one side, a new group if there is none.
    fn move_target_sideways(
        &mut self,
        target: Target,
        right: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(doc) = target.doc {
            self.groups.move_to_side(target.group, doc, right);
            self.focus_active_editor(w, cx);
        }
    }

    /// Documents of group `group`, in tab order.
    pub fn group_docs(&self, group: usize) -> Vec<DocId> {
        self.groups
            .groups()
            .get(group)
            .map(|g| g.tabs().iter().map(|t| t.doc).collect())
            .unwrap_or_default()
    }

    /// `workbench.action.splitEditor`: a new group right of the active one shows the active
    /// editor too, with a view of its own on the same text.
    pub fn split_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self
            .groups
            .active_doc()
            .filter(|d| self.has_single_view(*d))
        {
            Some(_) => self.groups.split_right_moving(),
            None => self.groups.split_right(),
        };
        self.focus_active_editor(window, cx);
    }

    /// Cmd+1…: focus the group at `index`; one past the last opens a new empty group.
    pub fn focus_group(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.groups.focus_group(index) {
            self.focus_active_editor(window, cx);
        }
    }

    pub fn move_active_to_group(&mut self, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.groups.active_index();
        if let Some(doc) = self.groups.active_doc() {
            self.groups.move_to_group(doc, from, to, None);
            self.focus_active_editor(window, cx);
        }
    }

    /// Close every editor of `group` (asking for dirty ones) and the group with them.
    pub fn close_group(&mut self, group: usize, window: &mut Window, cx: &mut Context<Self>) {
        let docs = self.group_docs(group);
        if docs.is_empty() {
            if self.groups.len() > 1 {
                self.groups.close_group(group);
            }
            self.focus_active_editor(window, cx);
            return;
        }
        self.close_docs(group, docs, window, cx);
    }

    /// `workbench.action.closeAllEditors` (`excludeSticky`): the pinned tabs stay; one
    /// confirmation lists every dirty editor of the others, in every group
    /// ([`Workbench::confirm_dirty`], VS Code `AbstractCloseAllAction`); Cancel closes
    /// nothing.
    pub fn close_all_editors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<DocId> = (0..self.groups.len())
            .flat_map(|g| self.unpinned_docs(g))
            .collect();
        // Each group's tabs close left to right, the active one last, so that Reopen Closed
        // Editor finds each at the index it had when its turn came.
        let per_group: Vec<_> = (0..self.groups.len())
            .map(|g| {
                let docs = self.closing_order(g, self.unpinned_docs(g), CloseOrder::Tabs);
                (self.groups.groups()[g].id, docs)
            })
            .collect();
        self.confirm_dirty_in(Some(ids.clone()), window, cx, move |wb, window, cx| {
            for (gid, docs) in per_group {
                for id in docs {
                    wb.remove_from_group(gid, id, cx);
                }
            }
            for id in ids {
                wb.forget_document(id);
            }
            wb.focus_active_editor(window, cx);
        });
    }

    /// Close every editor, pinned or not, after one dirty confirmation, then run `closed`;
    /// neither happens when the user cancels or a save fails.
    pub(crate) fn close_all_editors_then(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        closed: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.confirm_dirty(window, cx, move |wb, window, cx| {
            let ids: Vec<DocId> = wb.documents.iter().map(|d| d.id).collect();
            for id in ids {
                wb.forget_document(id);
            }
            wb.focus_active_editor(window, cx);
            closed(wb, window, cx);
        });
    }

    /// `workbench.action.closeActiveEditor`. With `workbench.editor.preventPinnedEditorClose`
    /// `keyboard` or `keyboardAndMouse` (the default) the keyboard does not close a pinned
    /// tab: the first unpinned editor of the group, else of any group, is shown instead.
    pub(crate) fn close_editor_command(
        &mut self,
        target: Target,
        keyboard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = target.doc else { return };
        let Some(group) = self.groups.groups().get(target.group) else {
            return;
        };
        let pinned = group.index_of(doc).is_some_and(|i| group.is_sticky(i));
        if keyboard && pinned && self.keyboard_cannot_close_pinned() {
            let first_unpinned = self
                .unpinned_docs(target.group)
                .first()
                .map(|d| (target.group, *d))
                .or_else(|| {
                    (0..self.groups.len())
                        .flat_map(|g| self.unpinned_docs(g).into_iter().map(move |d| (g, d)))
                        .next()
                });
            if let Some((group, doc)) = first_unpinned
                && let Some(tab) = self
                    .groups
                    .groups()
                    .get(group)
                    .and_then(|g| g.index_of(doc))
            {
                self.activate(group, tab, window, cx);
            }
            return;
        }
        self.close(target.group, doc, window, cx);
    }

    /// A middle click on a tab: it closes, unless it is pinned and
    /// `workbench.editor.preventPinnedEditorClose` is `mouse`, `keyboardAndMouse` (the
    /// default) or not a value of the enum.
    pub(crate) fn close_tab_with_mouse(
        &mut self,
        group: usize,
        doc: DocId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(g) = self.groups.groups().get(group) else {
            return;
        };
        let pinned = g.index_of(doc).is_some_and(|i| g.is_sticky(i));
        let blocked = !matches!(
            self.settings
                .value(concat!("workbench.editor.", "preventPinnedEditorClose"))
                .as_ref()
                .and_then(|v| v.as_str()),
            Some("keyboard" | "never")
        );
        if !(pinned && blocked) {
            self.close(group, doc, window, cx);
        }
    }

    /// `workbench.editor.preventPinnedEditorClose` blocks the keyboard: `keyboard`,
    /// `keyboardAndMouse`, and any value outside the enum (VS Code's default is
    /// `keyboardAndMouse`). Only `mouse` and `never` let the keyboard close a pinned tab.
    fn keyboard_cannot_close_pinned(&self) -> bool {
        !matches!(
            self.settings
                .value(concat!("workbench.editor.", "preventPinnedEditorClose"))
                .as_ref()
                .and_then(|v| v.as_str()),
            Some("mouse" | "never")
        )
    }

    pub fn open_editor_at_index(
        &mut self,
        tab: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let g = self.groups.active_index();
        if tab < self.groups.active_group().tabs().len() {
            self.activate(g, tab, window, cx);
        }
    }

    /// Where a tab dropped at `pointer` on group `group`'s tab strip goes: before the tab
    /// under it when over its left half, after it when over its right half (VS Code
    /// `getTabDragOverLocation`), else at the end (`None`).
    pub(crate) fn tab_drop_index(
        &self,
        group: usize,
        pointer: gpui::Point<gpui::Pixels>,
    ) -> Option<usize> {
        let n = self.groups.groups().get(group)?.tabs().len();
        (0..n).find_map(|ix| {
            let b = self.tab_bounds.get(&(group, ix))?;
            (pointer.x >= b.left() && pointer.x < b.right()).then(|| {
                if pointer.x - b.left() <= b.size.width / 2. {
                    ix
                } else {
                    ix + 1
                }
            })
        })
    }

    /// The insertion point the drop line marks in group `group`, while a tab is dragged over
    /// its strip.
    pub(crate) fn tab_drop_line(&self, group: usize, cx: &gpui::App) -> Option<usize> {
        let (g, pointer) = self.tab_drag_pointer?;
        if g != group || !cx.has_active_drag() {
            return None;
        }
        let n = self.groups.groups().get(group)?.tabs().len();
        Some(self.tab_drop_index(group, pointer).unwrap_or(n))
    }

    /// A dragged tab was dropped on group `to`'s tab strip at `pointer`.
    pub fn drop_tab_at(
        &mut self,
        from: usize,
        doc: DocId,
        to: usize,
        pointer: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = self.tab_drop_index(to, pointer);
        self.tab_drag_pointer = None;
        self.tab_bounds.clear();
        self.drop_tab_from(from, doc, to, index, window, cx);
    }

    /// Drop a dragged tab: before tab `index` of group `to` (`None`: at the end).
    pub fn drop_tab(
        &mut self,
        doc: DocId,
        to: usize,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(from) = self.groups.groups().iter().position(|g| g.contains(doc)) else {
            return;
        };
        self.drop_tab_from(from, doc, to, index, window, cx);
    }

    /// [`Workbench::drop_tab`] for a tab dragged from group `from` (a document can be a tab
    /// of several groups). The group may be gone or no longer hold the tab by the time it is
    /// dropped: then nothing moves.
    pub fn drop_tab_from(
        &mut self,
        from: usize,
        doc: DocId,
        to: usize,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .groups
            .groups()
            .get(from)
            .is_some_and(|g| g.contains(doc))
        {
            return;
        }
        if from == to {
            let Some(at) = self.groups.groups()[from].index_of(doc) else {
                return;
            };
            let n = self.groups.groups()[from].tabs().len();
            let target = index.unwrap_or(n);
            let target = if at < target { target - 1 } else { target };
            self.groups.move_tab(from, at, target.min(n - 1));
            if let Some(t) = self.groups.groups()[from].index_of(doc) {
                self.groups.activate(from, t);
            }
        } else {
            self.groups.move_to_group(doc, from, to, index);
        }
        self.focus_active_editor(window, cx);
    }
}
