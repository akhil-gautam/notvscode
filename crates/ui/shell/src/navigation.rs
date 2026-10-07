//! Back, Forward and Last Edit Location (VS Code's `HistoryService`): the shell feeds the
//! navigation stacks of [`nv_workspace::nav_history`] with the active editor's changes, and
//! shows the entry a command goes to.
use crate::{
    documents::{DocId, Document},
    globals::KeymapGlobal,
    workbench::Workbench,
};
use gpui::{App, Context, Window};
use nv_keymap::ContextKeys;
use nv_text::{SelRange, Selections};
use nv_workspace::GroupId;
use nv_workspace::nav_history::{Entry, Filter, NavStacks, Pane, Reason, Sel};
use std::path::{Path, PathBuf};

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

/// What a history entry stands for. VS Code stores files as resources, not as open editors:
/// closing a tab keeps the entry, and Back opens the file again. An editor with no file
/// (an untitled editor, a diff, a pane) is the document itself, and goes with it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum NavResource {
    Path(PathBuf),
    Doc(DocId),
}

/// An interned [`NavResource`]: the history's own `Copy` key for an editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NavId(u32);

/// What the history needs to know of the shell's tabs between two syncs.
#[derive(Default)]
pub(crate) struct NavTracking {
    /// Every resource an entry may name, by [`NavId`] (the index).
    resources: Vec<NavResource>,
    /// Every tab as `(group, resource)` at the last sync.
    tabs: Vec<(GroupId, NavId)>,
    /// The active pane's group and resource at the last sync.
    active: Option<(GroupId, NavId)>,
    /// The text version of each document at the last event, to tell an edit from a move.
    versions: std::collections::HashMap<DocId, u64>,
}

impl NavTracking {
    fn intern(&mut self, resource: NavResource) -> NavId {
        let at = self
            .resources
            .iter()
            .position(|r| *r == resource)
            .unwrap_or_else(|| {
                self.resources.push(resource);
                self.resources.len() - 1
            });
        NavId(at as u32)
    }

    fn resource(&self, id: NavId) -> Option<&NavResource> {
        self.resources.get(id.0 as usize)
    }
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

    /// The history's key for what document `doc` shows.
    fn nav_id(&mut self, doc: DocId) -> Option<NavId> {
        let resource = {
            let d = self.doc(doc)?;
            Self::nav_resource_of(d)
        };
        Some(self.nav_tracking.intern(resource))
    }

    /// A file is its (resolved) path; an editor without one is the document.
    fn nav_resource_of(doc: &Document) -> NavResource {
        match doc.key.clone().or_else(|| doc.path.clone()) {
            Some(path) => NavResource::Path(path),
            None => NavResource::Doc(doc.id),
        }
    }

    /// The document that shows what `id` stands for, if one is open.
    fn nav_document(&self, id: NavId) -> Option<&Document> {
        match self.nav_tracking.resource(id)? {
            NavResource::Doc(doc) => self.doc(*doc),
            NavResource::Path(path) => self
                .documents
                .iter()
                .find(|d| d.key.as_ref().or(d.path.as_ref()) == Some(path)),
        }
    }

    /// The files the history names, by entry of the global stack. For tests.
    #[doc(hidden)]
    pub fn nav_entry_paths(&self) -> Vec<Option<PathBuf>> {
        self.nav
            .selections
            .entries()
            .iter()
            .map(|e| match self.nav_tracking.resource(e.doc) {
                Some(NavResource::Path(p)) => Some(p.clone()),
                _ => None,
            })
            .collect()
    }

    /// The active pane as the history sees it.
    pub(crate) fn nav_pane(&mut self, cx: &App) -> Pane<NavId> {
        let Some(id) = self.active_document().map(|d| d.id) else {
            return Pane::None;
        };
        let Some(doc) = self.nav_id(id) else {
            return Pane::None;
        };
        let group = self.groups.active_group().id;
        let other = self
            .active_document()
            .is_some_and(|d| d.pane.is_some() || d.diff.is_some());
        let Some(view) = self.active_view().filter(|_| !other) else {
            return Pane::Other { group, doc };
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
            doc,
            sel: Sel {
                anchor: at(sel.anchor),
                head: at(sel.head),
            },
        }
    }

    /// Brings the history up to date with the tabs: entries of a moved document follow it,
    /// entries of a group that closed go, and a different active editor is noted. Closing a
    /// tab keeps its entries (Back opens the file again); they go when the file does
    /// ([`Workbench::nav_files_changed`]). Runs after every change of the tabs (see
    /// [`Workbench::sync_editor_state`]).
    pub(crate) fn nav_sync(&mut self, cx: &mut Context<Self>) {
        let tabs: Vec<(GroupId, DocId)> = self
            .groups
            .groups()
            .iter()
            .flat_map(|g| g.tabs().iter().map(move |t| (g.id, t.doc)))
            .collect();
        let now: Vec<(GroupId, NavId)> = tabs
            .iter()
            .filter_map(|(g, d)| Some((*g, self.nav_id(*d)?)))
            .collect();
        let old = std::mem::replace(&mut self.nav_tracking.tabs, now.clone());
        for &(group, id) in &old {
            if now.contains(&(group, id)) {
                continue;
            }
            // Shown in a group it was not in before: it moved.
            if let Some(&(to, _)) = now
                .iter()
                .find(|(g, d)| *d == id && !old.contains(&(*g, *d)))
            {
                self.nav.move_group(id, group, to);
            }
        }
        // A group that closed.
        let live: Vec<GroupId> = self.groups.groups().iter().map(|g| g.id).collect();
        let stale: Vec<GroupId> = [&self.nav.selections, &self.nav.edits, &self.nav.navigations]
            .iter()
            .flat_map(|s| s.entries().iter().map(|e| e.group))
            .filter(|g| !live.contains(g))
            .collect();
        for group in stale {
            self.nav.remove_group(group);
        }
        // An editor with no file goes with its document.
        let gone: Vec<NavId> = self
            .nav_tracking
            .resources
            .iter()
            .enumerate()
            .filter_map(|(at, r)| match r {
                NavResource::Doc(doc) if self.doc(*doc).is_none() => Some(NavId(at as u32)),
                _ => None,
            })
            .collect();
        for id in gone {
            self.nav.remove_doc(id);
        }
        let documents = &self.documents;
        self.nav_tracking
            .versions
            .retain(|id, _| documents.iter().any(|d| d.id == *id));
        self.nav_seed_versions(cx);
        let pane = self.nav_pane(cx);
        let active = match pane {
            Pane::Text { group, doc, .. } | Pane::Other { group, doc } => Some((group, doc)),
            Pane::None => None,
        };
        let groups = &self.groups;
        self.activations
            .retain(|g, d| groups.groups().iter().any(|x| x.id == g && x.contains(d)));
        if active != self.nav_tracking.active {
            if let Some(doc) = self.groups.active_doc() {
                self.activations.bump(self.groups.active_group().id, doc);
            }
            self.nav_tracking.active = active;
            self.nav.handle_active_editor_change(pane);
        }
    }

    /// Files changed on disk: the history forgets those that are gone (VS Code removes a
    /// deleted file's entries from every stack).
    pub(crate) fn nav_files_changed(&mut self, changed: &[PathBuf]) {
        let gone: Vec<NavId> = self
            .nav_tracking
            .resources
            .iter()
            .enumerate()
            .filter_map(|(at, r)| match r {
                NavResource::Path(p) if changed.iter().any(|c| p.starts_with(c)) && !p.exists() => {
                    Some(NavId(at as u32))
                }
                _ => None,
            })
            .collect();
        for id in gone {
            self.nav.remove_doc(id);
        }
        for path in changed.iter().filter(|p| !p.exists()) {
            self.closed_path_gone(path);
        }
    }

    /// A file or folder was renamed or moved: its entries follow it. Entries are keyed by
    /// resolved path, so the old name is matched as `from_key` and the new one is resolved.
    #[doc(hidden)]
    pub fn nav_path_renamed(&mut self, from: &Path, from_key: &Path, to: &Path) {
        let to_key = crate::documents::dedupe_key(to);
        self.closed_path_renamed(from, to);
        self.closed_path_renamed(from_key, &to_key);
        for resource in &mut self.nav_tracking.resources {
            let NavResource::Path(p) = resource else {
                continue;
            };
            if let Ok(rest) = p.strip_prefix(from_key) {
                *p = to_key.join(rest);
            } else if let Ok(rest) = p.strip_prefix(from) {
                *p = to.join(rest);
            }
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
        let active = self.nav_pane(cx);
        let mut target: Option<Entry<NavId>> = None;
        let mut take = |e: &Entry<NavId>| target = Some(*e);
        let stack = self.nav.stack(filter);
        let moved = match step {
            Step::Back => stack.go_back(active, &mut take),
            Step::Forward => stack.go_forward(active, &mut take),
            Step::Previous => stack.go_previous(active, &mut take),
            Step::Last => stack.go_last(&mut take),
        };
        if let Some(entry) = target.filter(|_| moved) {
            self.nav_open(entry, window, cx);
        }
    }

    /// Shows `entry`: its group and tab (opening the file again when its tab was closed),
    /// and the selection it recorded. What the editors report meanwhile only moves the
    /// stacks' state.
    fn nav_open(&mut self, entry: Entry<NavId>, window: &mut Window, cx: &mut Context<Self>) {
        let stacks: [Filter; 3] = [Filter::Global, Filter::Edits, Filter::Navigations];
        for f in stacks {
            self.nav.stack(f).set_navigating(true);
        }
        let group = self
            .groups
            .index_of_group(entry.group)
            .unwrap_or_else(|| self.groups.active_index());
        self.groups.focus_group(group);
        let open = self.nav_document(entry.doc).map(|d| d.id);
        match open {
            Some(doc) => self.nav_show(doc, entry, group, window, cx),
            None => match self.nav_tracking.resource(entry.doc).cloned() {
                Some(NavResource::Path(path)) => {
                    // The file's tab was closed: open it again, at the place the entry names
                    // once it is loaded.
                    self.pending_goto = entry.sel.map(|s| crate::quick_open::PendingGoto {
                        path: path.clone(),
                        line: s.head.0,
                        column: Some(s.head.1),
                        end: None,
                    });
                    self.open_path_with(path, nv_workspace::OpenMode::Preview, window, cx);
                }
                // An editor that is gone, and cannot be opened again.
                _ => self.nav.remove_doc(entry.doc),
            },
        }
        for f in stacks {
            self.nav.stack(f).set_navigating(false);
        }
    }

    /// Shows open document `doc` in `group` with the entry's selection.
    fn nav_show(
        &mut self,
        doc: DocId,
        entry: Entry<NavId>,
        group: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.groups.groups()[group].index_of(doc) {
            Some(tab) => self.groups.activate(group, tab),
            None => {
                self.groups
                    .open(doc, nv_workspace::OpenMode::Pinned, Some(group));
            }
        }
        if let Some(sel) = entry.sel
            && let Some(view) = self
                .doc(doc)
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
        ctx.set_bool("canReopenClosedEditor", self.recently_closed.can_reopen());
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
