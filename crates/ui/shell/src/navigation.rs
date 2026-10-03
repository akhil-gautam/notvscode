//! Back, Forward and Last Edit Location (VS Code's `HistoryService`): the shell feeds the
//! navigation stacks of [`nv_workspace::nav_history`] with the active editor's changes, and
//! shows the entry a command goes to.
use crate::{documents::DocId, globals::KeymapGlobal, workbench::Workbench};
use gpui::{App, Context, Window};
use nv_keymap::ContextKeys;
use nv_text::{SelRange, Selections};
use nv_workspace::GroupId;
use nv_workspace::nav_history::{Entry, Filter, NavStacks, Pane, Reason, Sel};

/// Why the next selection change the shell makes itself happens (VS Code's selection
/// `source`). What the user does with keys and the mouse is `User`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SelectionSource {
    #[default]
    User,
    /// A change made through the API (`"api"`).
    Programmatic,
    /// Opening a location (`"code.navigation"`).
    Navigation,
    /// Going to a definition, a reference, a line or a symbol (`"code.jump"`).
    Jump,
}

impl SelectionSource {
    /// `toEditorPaneSelectionChangeReason`.
    pub fn reason(self) -> Reason {
        match self {
            SelectionSource::User => Reason::User,
            SelectionSource::Programmatic => Reason::Programmatic,
            SelectionSource::Navigation => Reason::Navigation,
            SelectionSource::Jump => Reason::Jump,
        }
    }
}

/// A move through one of the stacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Back,
    Forward,
    Previous,
    Last,
}

/// What the history needs to know of the shell's tabs between two syncs.
#[derive(Default)]
pub(crate) struct NavTracking {
    /// Every tab as `(group, document)` at the last sync.
    tabs: Vec<(GroupId, DocId)>,
    /// The active pane's group and document at the last sync.
    active: Option<(GroupId, DocId)>,
    /// The text version of each document at the last event, to tell an edit from a move.
    versions: std::collections::HashMap<DocId, u64>,
}

impl Workbench {
    /// The source for the next selection change the shell makes itself. The event that
    /// change causes reads and resets it. If the selection does not move there is no event,
    /// so the source is also reset once the effects queued so far have run: effects run in
    /// the order they were queued, and the change's event is queued after this call, so the
    /// reset waits one more round (a defer from inside a defer) to come after it.
    pub(crate) fn with_selection_source(
        &mut self,
        source: SelectionSource,
        cx: &mut Context<Self>,
    ) {
        self.selection_source = source;
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            cx.defer(move |cx| {
                this.update(cx, |wb, _| wb.selection_source = SelectionSource::User)
                    .ok();
            });
        });
    }

    pub fn can_go_back(&self) -> bool {
        self.nav.selections.can_go_back()
    }

    pub fn can_go_forward(&self) -> bool {
        self.nav.selections.can_go_forward()
    }

    /// The title bar's arrows: `(back, forward)` enabled.
    pub fn title_nav_enabled(&self) -> (bool, bool) {
        (self.can_go_back(), self.can_go_forward())
    }

    pub fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.nav_go(Filter::Global, Step::Back, window, cx);
    }

    pub fn go_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.nav_go(Filter::Global, Step::Forward, window, cx);
    }

    /// The active pane as the history sees it.
    pub(crate) fn nav_pane(&self, cx: &App) -> Pane<DocId> {
        let Some(doc) = self.active_document() else {
            return Pane::None;
        };
        let group = self.groups.active_group().id;
        if doc.pane.is_some() || doc.diff.is_some() {
            return Pane::Other { group, doc: doc.id };
        }
        let Some(view) = self.active_view() else {
            return Pane::Other { group, doc: doc.id };
        };
        let ed = view.read(cx).editor();
        let rope = ed.rope();
        let sel = ed.selections().primary();
        let at = |offset: usize| {
            let p = rope.offset_to_point(offset);
            (p.row as u32 + 1, p.col as u32 + 1)
        };
        Pane::Text {
            group,
            doc: doc.id,
            sel: Sel {
                anchor: at(sel.anchor),
                head: at(sel.head),
            },
        }
    }

    /// Brings the history up to date with the tabs: entries of closed documents and groups
    /// go, entries of a moved document follow it, and a different active editor is noted.
    /// Runs after every change of the tabs (see [`Workbench::sync_editor_state`]).
    pub(crate) fn nav_sync(&mut self, cx: &mut Context<Self>) {
        let now: Vec<(GroupId, DocId)> = self
            .groups
            .groups()
            .iter()
            .flat_map(|g| g.tabs().iter().map(move |t| (g.id, t.doc)))
            .collect();
        let old = std::mem::replace(&mut self.nav_tracking.tabs, now.clone());
        for &(group, doc) in &old {
            if now.contains(&(group, doc)) {
                continue;
            }
            if let Some(&(to, _)) = now
                .iter()
                .find(|(g, d)| *d == doc && !old.contains(&(*g, *d)))
            {
                self.nav.move_group(doc, group, to);
            } else if !now.iter().any(|(_, d)| *d == doc) {
                self.nav.remove_doc(doc);
                self.nav_tracking.versions.remove(&doc);
            } else if !now.iter().any(|(g, _)| *g == group) {
                self.nav.remove_group(group);
            }
        }
        // A group that closed with no tab left in it.
        let live: Vec<GroupId> = self.groups.groups().iter().map(|g| g.id).collect();
        let stale: Vec<GroupId> = [&self.nav.selections, &self.nav.edits, &self.nav.navigations]
            .iter()
            .flat_map(|s| s.entries().iter().map(|e| e.group))
            .filter(|g| !live.contains(g))
            .collect();
        for group in stale {
            self.nav.remove_group(group);
        }
        self.nav_seed_versions(cx);
        let pane = self.nav_pane(cx);
        let active = match pane {
            Pane::Text { group, doc, .. } | Pane::Other { group, doc } => Some((group, doc)),
            Pane::None => None,
        };
        if active != self.nav_tracking.active {
            self.nav_tracking.active = active;
            self.nav.handle_active_editor_change(pane);
        }
    }

    /// Remembers the text version of every loaded document not yet known, so that the first
    /// change reads as an edit only when the text changed.
    pub(crate) fn nav_seed_versions(&mut self, cx: &App) {
        for doc in &self.documents {
            if doc.loading || self.nav_tracking.versions.contains_key(&doc.id) {
                continue;
            }
            let version = doc.primary_view().read(cx).editor().version();
            self.nav_tracking.versions.insert(doc.id, version);
        }
    }

    /// An editor of document `id` reported a change. Only the active pane's changes are
    /// history: the text changing is an edit, the selection alone moving has the reason of
    /// [`SelectionSource`].
    pub(crate) fn nav_editor_changed(&mut self, id: DocId, from: gpui::EntityId, cx: &mut App) {
        let version = self
            .doc(id)
            .filter(|d| !d.loading)
            .map(|d| d.primary_view().read(cx).editor().version());
        let edited = version.is_some_and(|v| {
            self.nav_tracking
                .versions
                .insert(id, v)
                .is_some_and(|old| old != v)
        });
        let is_active = self.active_view().is_some_and(|v| v.entity_id() == from);
        if !is_active {
            return;
        }
        let source = std::mem::take(&mut self.selection_source);
        let reason = if edited {
            Reason::Edit
        } else {
            source.reason()
        };
        let pane = self.nav_pane(cx);
        self.nav.handle_active_editor_selection_change(pane, reason);
    }

    /// Moves through a stack and shows the entry it lands on.
    fn nav_go(&mut self, filter: Filter, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        // An entry whose document has gone is dropped and the move is tried again.
        for _ in 0..=nv_workspace::nav_history::MAX_STACK_SIZE {
            let active = self.nav_pane(cx);
            let mut target: Option<Entry<DocId>> = None;
            let mut take = |e: &Entry<DocId>| target = Some(*e);
            let stack = self.nav.stack(filter);
            let moved = match step {
                Step::Back => stack.go_back(active, &mut take),
                Step::Forward => stack.go_forward(active, &mut take),
                Step::Previous => stack.go_previous(active, &mut take),
                Step::Last => stack.go_last(&mut take),
            };
            let Some(entry) = target.filter(|_| moved) else {
                return;
            };
            if self.doc(entry.doc).is_none() {
                self.nav.remove_doc(entry.doc);
                continue;
            }
            self.nav_open(entry, window, cx);
            return;
        }
    }

    /// Shows `entry`: its group and tab, and the selection it recorded. What the editors
    /// report meanwhile only moves the stacks' state.
    fn nav_open(&mut self, entry: Entry<DocId>, window: &mut Window, cx: &mut Context<Self>) {
        let stacks: [Filter; 3] = [Filter::Global, Filter::Edits, Filter::Navigations];
        for f in stacks {
            self.nav.stack(f).set_navigating(true);
        }
        let group = self
            .groups
            .index_of_group(entry.group)
            .unwrap_or_else(|| self.groups.active_index());
        self.groups.focus_group(group);
        match self.groups.groups()[group].index_of(entry.doc) {
            Some(tab) => self.groups.activate(group, tab),
            None => {
                self.groups
                    .open(entry.doc, nv_workspace::OpenMode::Pinned, Some(group));
            }
        }
        if let Some(sel) = entry.sel
            && let Some(view) = self
                .doc(entry.doc)
                .and_then(|d| d.view_in(entry.group).or(Some(d.primary_view())))
                .cloned()
        {
            self.with_selection_source(SelectionSource::Programmatic, cx);
            view.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    let rope = e.rope();
                    let offset = |(line, col): (u32, u32)| {
                        rope.point_to_offset(nv_text::Point {
                            row: line.saturating_sub(1) as usize,
                            col: col.saturating_sub(1) as usize,
                        })
                    };
                    let (anchor, head) = (offset(sel.anchor), offset(sel.head));
                    e.set_selections(Selections::single(SelRange::new(anchor, head)));
                    e.reveal_offset_center_if_outside(head);
                })
            });
        }
        self.focus_active_editor(window, cx);
        for f in stacks {
            self.nav.stack(f).set_navigating(false);
        }
    }

    /// The history's context keys (`HistoryService.updateContextKeys`).
    pub(crate) fn write_nav_context(&self, ctx: &mut ContextKeys) {
        let NavStacks {
            selections,
            edits,
            navigations,
        } = &self.nav;
        ctx.set_bool("canNavigateBack", selections.can_go_back());
        ctx.set_bool("canNavigateForward", selections.can_go_forward());
        ctx.set_bool(
            "canNavigateBackInNavigationLocations",
            navigations.can_go_back(),
        );
        ctx.set_bool(
            "canNavigateForwardInNavigationLocations",
            navigations.can_go_forward(),
        );
        ctx.set_bool(
            "canNavigateToLastNavigationLocation",
            navigations.can_go_last(),
        );
        ctx.set_bool("canNavigateBackInEditLocations", edits.can_go_back());
        ctx.set_bool("canNavigateForwardInEditLocations", edits.can_go_forward());
        ctx.set_bool("canNavigateToLastEditLocation", edits.can_go_last());
        // There is no list of recently closed editors yet.
        ctx.set_bool("canReopenClosedEditor", false);
    }

    /// The tooltip of a title bar arrow: its title and keybinding, as VS Code's.
    pub(crate) fn nav_tooltip(&self, title: &str, command: &str, cx: &App) -> String {
        let keymap = &cx.global::<KeymapGlobal>().keymap;
        // The bindings' clauses only read the history's keys; the whole context is dearer
        // than a frame should pay for.
        let mut ctx = ContextKeys::new();
        self.write_nav_context(&mut ctx);
        match keymap.primary_binding_for(command, &ctx) {
            Some(binding) => format!("{title} ({})", nv_keymap::mac_label(&binding)),
            None => title.to_string(),
        }
    }

    /// `workbench.editor.mouseBackForwardToNavigate`, default on.
    pub(crate) fn mouse_navigates(&self) -> bool {
        self.settings
            .value("workbench.editor.mouseBackForwardToNavigate")
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
    }
}

pub(crate) fn register_navigation_commands(
    reg: &mut nv_command::Registry<crate::globals::AppHandler>,
) {
    use crate::commands::register_on_workbench;
    let go = |filter, step| {
        move |wb: &mut Workbench, window: &mut Window, cx: &mut Context<Workbench>| {
            wb.nav_go(filter, step, window, cx)
        }
    };
    // `register_on_workbench` takes a `Copy` closure: build one per command.
    register_on_workbench(
        reg,
        "workbench.action.navigateBack",
        "Go Back",
        None,
        go(Filter::Global, Step::Back),
    );
    register_on_workbench(
        reg,
        "workbench.action.navigateForward",
        "Go Forward",
        None,
        go(Filter::Global, Step::Forward),
    );
    register_on_workbench(
        reg,
        "workbench.action.navigateLast",
        "Go Previous",
        None,
        go(Filter::Global, Step::Previous),
    );
    register_on_workbench(
        reg,
        "workbench.action.navigateToLastEditLocation",
        "Go to Last Edit Location",
        None,
        go(Filter::Edits, Step::Last),
    );
    register_on_workbench(
        reg,
        "workbench.action.navigateBackInEditLocations",
        "Go Back in Edit Locations",
        None,
        go(Filter::Edits, Step::Back),
    );
    register_on_workbench(
        reg,
        "workbench.action.navigateForwardInEditLocations",
        "Go Forward in Edit Locations",
        None,
        go(Filter::Edits, Step::Forward),
    );
    register_on_workbench(
        reg,
        "workbench.action.navigatePreviousInEditLocations",
        "Go Previous in Edit Locations",
        None,
        go(Filter::Edits, Step::Previous),
    );
    register_on_workbench(
        reg,
        "workbench.action.navigateBackInNavigationLocations",
        "Go Back in Navigation Locations",
        None,
        go(Filter::Navigations, Step::Back),
    );
    register_on_workbench(
        reg,
        "workbench.action.navigateForwardInNavigationLocations",
        "Go Forward in Navigation Locations",
        None,
        go(Filter::Navigations, Step::Forward),
    );
    register_on_workbench(
        reg,
        "workbench.action.navigatePreviousInNavigationLocations",
        "Go Previous in Navigation Locations",
        None,
        go(Filter::Navigations, Step::Previous),
    );
    register_on_workbench(
        reg,
        "workbench.action.navigateToLastNavigationLocation",
        "Go to Last Navigation Location",
        None,
        go(Filter::Navigations, Step::Last),
    );
}
