//! Navigation history, after VS Code's `EditorNavigationStack`: three stacks of editor
//! locations (every selection, the edits, the navigations) with the rules for when a new
//! selection adds an entry and when it replaces the current one. Headless: the shell feeds
//! it what the active editor pane is, and gets back the entry to show.
use crate::GroupId;

/// At most this many entries are kept per stack.
pub const MAX_STACK_SIZE: usize = 50;

/// Selections fewer than this many lines apart are "near" (the same neighbourhood).
pub const TEXT_EDITOR_SELECTION_THRESHOLD: u32 = 10;

/// Why a selection changed (`EditorPaneSelectionChangeReason`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Programmatic = 1,
    User = 2,
    Edit = 3,
    Navigation = 4,
    Jump = 5,
}

/// How far two selections are apart (`EditorSelectionCompareResult`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Closeness {
    Same = 1,
    Near = 2,
    Far = 3,
}

/// A selection: 1-based lines and columns, as VS Code's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sel {
    pub anchor: (u32, u32),
    pub head: (u32, u32),
}

impl Sel {
    /// The smaller of the two ends' lines.
    pub fn line(&self) -> u32 {
        self.anchor.0.min(self.head.0)
    }

    /// `C3i.compare`: by the lines alone.
    pub fn compare(&self, other: &Sel) -> Closeness {
        let (a, b) = (self.line(), other.line());
        if a == b {
            Closeness::Same
        } else if a.abs_diff(b) < TEXT_EDITOR_SELECTION_THRESHOLD {
            Closeness::Near
        } else {
            Closeness::Far
        }
    }
}

/// A place in the history. `sel` is `None` for an editor that has no selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry<D> {
    pub group: GroupId,
    pub doc: D,
    pub sel: Option<Sel>,
}

/// What the active editor pane is, for [`NavStack::notify_navigation`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane<D> {
    /// An editor with a selection.
    Text { group: GroupId, doc: D, sel: Sel },
    /// An editor without one (an image, a diff, a settings page).
    Other { group: GroupId, doc: D },
    /// No editor.
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    /// Every selection change.
    Global,
    /// Edits only.
    Edits,
    /// Navigations and jumps only.
    Navigations,
}

/// What the stack last saw of the active editor (`EditorSelectionState`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SelState<D> {
    group: GroupId,
    doc: D,
    sel: Option<Sel>,
    reason: Option<Reason>,
}

impl<D: Copy + PartialEq> SelState<D> {
    /// `justifiesNewNavigationEntry`.
    fn justifies_new_entry(&self, next: &SelState<D>) -> bool {
        if self.group != next.group || self.doc != next.doc {
            return true;
        }
        let (Some(a), Some(b)) = (self.sel, next.sel) else {
            return true;
        };
        match a.compare(&b) {
            Closeness::Near => matches!(next.reason, Some(Reason::Navigation | Reason::Jump)),
            Closeness::Far => true,
            Closeness::Same => false,
        }
    }
}

/// Sets a flag while it lives and clears it when dropped, so a panic in the callback
/// cannot leave the stack navigating.
struct Navigating<'a>(&'a mut bool);

impl<'a> Navigating<'a> {
    fn new(flag: &'a mut bool) -> Self {
        *flag = true;
        Navigating(flag)
    }
}

impl Drop for Navigating<'_> {
    fn drop(&mut self) {
        *self.0 = false;
    }
}

/// One history stack (`EditorNavigationStack`).
#[derive(Clone, Debug)]
pub struct NavStack<D> {
    filter: Filter,
    stack: Vec<Entry<D>>,
    /// -1 when the stack is empty.
    index: isize,
    /// Where the index was before it last moved; -1 for nowhere.
    previous_index: isize,
    navigating: bool,
    state: Option<SelState<D>>,
}

impl<D: Copy + PartialEq> NavStack<D> {
    pub fn new(filter: Filter) -> Self {
        NavStack {
            filter,
            stack: Vec::new(),
            index: -1,
            previous_index: -1,
            navigating: false,
            state: None,
        }
    }

    pub fn len(&self) -> usize {
        self.stack.len()
    }

    pub fn is_empty(&self) -> bool {
        self.stack.is_empty()
    }

    pub fn index(&self) -> Option<usize> {
        usize::try_from(self.index).ok()
    }

    pub fn entries(&self) -> &[Entry<D>] {
        &self.stack
    }

    pub fn current(&self) -> Option<&Entry<D>> {
        self.stack.get(self.index()?)
    }

    pub fn can_go_back(&self) -> bool {
        self.index > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.stack.len() as isize > self.index + 1
    }

    pub fn can_go_last(&self) -> bool {
        !self.stack.is_empty()
    }

    pub fn is_navigating(&self) -> bool {
        self.navigating
    }

    /// Marks the stack as navigating (or not) from outside. For a host whose `open` cannot
    /// run inside a `go_*` call (it needs the stack's owner), and which instead takes the
    /// entry the call returned and opens it with the flag set: what the editor reports
    /// meanwhile only moves the current state, as in `notify_navigation`.
    pub fn set_navigating(&mut self, navigating: bool) {
        self.navigating = navigating;
    }

    /// The active pane changed or its selection did (`notifyNavigation`).
    pub fn notify_navigation(&mut self, pane: Pane<D>, reason: Option<Reason>) {
        match pane {
            Pane::Text { group, doc, sel } => {
                let candidate = SelState {
                    group,
                    doc,
                    sel: Some(sel),
                    reason,
                };
                // While navigating the stack itself, only the state follows.
                if !self.navigating {
                    let entry = Entry {
                        group,
                        doc,
                        sel: Some(sel),
                    };
                    match &self.state {
                        Some(state) if !state.justifies_new_entry(&candidate) => {
                            self.add_or_replace(entry, true)
                        }
                        _ => self.add_or_replace(entry, false),
                    }
                }
                self.state = Some(candidate);
            }
            Pane::Other { group, doc } => {
                self.state = None;
                if !self.navigating {
                    self.add_or_replace(
                        Entry {
                            group,
                            doc,
                            sel: None,
                        },
                        false,
                    );
                }
            }
            Pane::None => self.state = None,
        }
    }

    /// `addOrReplace`: replaces the current entry when asked to or when the new one is
    /// the same place, otherwise adds after it, dropping what was ahead.
    pub fn add_or_replace(&mut self, entry: Entry<D>, replace: bool) {
        if self.navigating {
            return;
        }
        let replace = replace || self.current().is_some_and(|c| should_replace(c, &entry));
        if replace
            && let Some(slot) = usize::try_from(self.index)
                .ok()
                .and_then(|i| self.stack.get_mut(i))
        {
            *slot = entry;
            return;
        }
        self.stack.truncate((self.index + 1).max(0) as usize);
        self.stack.push(entry);
        if self.stack.len() > MAX_STACK_SIZE {
            self.stack.remove(0);
            if self.previous_index >= 0 {
                self.previous_index -= 1;
            }
        } else {
            self.set_index(self.index + 1);
        }
    }

    fn set_index(&mut self, index: isize) {
        self.previous_index = self.index;
        self.index = index;
    }

    /// Shows the current entry. The flag is set while `open` runs.
    fn navigate(&mut self, open: &mut dyn FnMut(&Entry<D>)) -> bool {
        let Some(entry) = self.current().copied() else {
            return false;
        };
        let _navigating = Navigating::new(&mut self.navigating);
        open(&entry);
        true
    }

    /// The edits and navigations stacks first go to the current entry when the editor is
    /// not showing it (`maybeGoCurrent`).
    fn maybe_go_current(&mut self, active: Pane<D>, open: &mut dyn FnMut(&Entry<D>)) -> bool {
        if self.filter == Filter::Global {
            return false;
        }
        let Some(current) = self.current().copied() else {
            return false;
        };
        let is_active = match (active, current.sel) {
            (Pane::Text { group, doc, sel }, Some(want)) => {
                group == current.group
                    && doc == current.doc
                    && sel.compare(&want) == Closeness::Same
            }
            (Pane::Other { group, doc }, None) => group == current.group && doc == current.doc,
            _ => false,
        };
        if is_active {
            return false;
        }
        self.navigate(open)
    }

    pub fn go_back(&mut self, active: Pane<D>, open: &mut dyn FnMut(&Entry<D>)) -> bool {
        if self.maybe_go_current(active, open) {
            return true;
        }
        if !self.can_go_back() {
            return false;
        }
        self.set_index(self.index - 1);
        self.navigate(open)
    }

    pub fn go_forward(&mut self, active: Pane<D>, open: &mut dyn FnMut(&Entry<D>)) -> bool {
        if self.maybe_go_current(active, open) {
            return true;
        }
        if !self.can_go_forward() {
            return false;
        }
        self.set_index(self.index + 1);
        self.navigate(open)
    }

    pub fn go_previous(&mut self, active: Pane<D>, open: &mut dyn FnMut(&Entry<D>)) -> bool {
        if self.maybe_go_current(active, open) {
            return true;
        }
        if self.previous_index < 0 || self.previous_index as usize >= self.stack.len() {
            return self.go_back_unchecked(open);
        }
        self.set_index(self.previous_index);
        self.navigate(open)
    }

    fn go_back_unchecked(&mut self, open: &mut dyn FnMut(&Entry<D>)) -> bool {
        if !self.can_go_back() {
            return false;
        }
        self.set_index(self.index - 1);
        self.navigate(open)
    }

    pub fn go_last(&mut self, open: &mut dyn FnMut(&Entry<D>)) -> bool {
        if self.stack.is_empty() {
            return false;
        }
        self.set_index(self.stack.len() as isize - 1);
        self.navigate(open)
    }

    pub fn remove_doc(&mut self, doc: D) {
        self.remove(|e| e.doc == doc);
    }

    pub fn remove_group(&mut self, group: GroupId) {
        self.remove(|e| e.group == group);
    }

    fn remove(&mut self, matches: impl Fn(&Entry<D>) -> bool) {
        let before = self.stack.len();
        self.stack.retain(|e| !matches(e));
        if self.stack.len() != before {
            self.flatten();
        }
        self.index = self.stack.len() as isize - 1;
        self.previous_index = -1;
    }

    /// Drops an entry that is now the same place as the one kept before it.
    fn flatten(&mut self) {
        let mut kept: Vec<Entry<D>> = Vec::with_capacity(self.stack.len());
        for entry in self.stack.drain(..) {
            if kept.last().is_some_and(|last| should_replace(&entry, last)) {
                continue;
            }
            kept.push(entry);
        }
        self.stack = kept;
    }

    /// A document moved between groups (`onWillMoveEditor`): its entries follow it.
    pub fn move_group(&mut self, doc: D, from: GroupId, to: GroupId) {
        for e in &mut self.stack {
            if e.doc == doc && e.group == from {
                e.group = to;
            }
        }
        if let Some(state) = &mut self.state
            && state.doc == doc
            && state.group == from
        {
            state.group = to;
        }
    }

    pub fn clear(&mut self) {
        self.stack.clear();
        self.index = -1;
        self.previous_index = -1;
        self.state = None;
    }
}

/// `shouldReplaceStackEntry`: whether `new` is the same place as `old`.
fn should_replace<D: Copy + PartialEq>(old: &Entry<D>, new: &Entry<D>) -> bool {
    if old.group != new.group || old.doc != new.doc {
        return false;
    }
    match (old.sel, new.sel) {
        (Some(a), Some(b)) => a.compare(&b) == Closeness::Same,
        (Some(_), None) => false,
        (None, _) => true,
    }
}

/// The window's three stacks (`EditorNavigationStacks`).
#[derive(Clone, Debug)]
pub struct NavStacks<D> {
    pub selections: NavStack<D>,
    pub edits: NavStack<D>,
    pub navigations: NavStack<D>,
}

impl<D: Copy + PartialEq> Default for NavStacks<D> {
    fn default() -> Self {
        Self::new()
    }
}

impl<D: Copy + PartialEq> NavStacks<D> {
    pub fn new() -> Self {
        NavStacks {
            selections: NavStack::new(Filter::Global),
            edits: NavStack::new(Filter::Edits),
            navigations: NavStack::new(Filter::Navigations),
        }
    }

    pub fn stack(&mut self, filter: Filter) -> &mut NavStack<D> {
        match filter {
            Filter::Global => &mut self.selections,
            Filter::Edits => &mut self.edits,
            Filter::Navigations => &mut self.navigations,
        }
    }

    /// A different editor became active.
    pub fn handle_active_editor_change(&mut self, pane: Pane<D>) {
        self.selections.notify_navigation(pane, None);
    }

    /// The active editor's selection changed.
    pub fn handle_active_editor_selection_change(&mut self, pane: Pane<D>, reason: Reason) {
        let previous = self.selections.current().copied();
        self.selections.notify_navigation(pane, Some(reason));
        match reason {
            Reason::Edit => self.edits.notify_navigation(pane, Some(reason)),
            Reason::Navigation | Reason::Jump if !self.selections.is_navigating() => {
                if reason == Reason::Jump
                    && !self.navigations.is_navigating()
                    && let Some(previous) = previous
                {
                    self.navigations.add_or_replace(previous, false);
                }
                self.navigations.notify_navigation(pane, Some(reason));
            }
            _ => {}
        }
    }

    pub fn remove_doc(&mut self, doc: D) {
        for s in [&mut self.selections, &mut self.edits, &mut self.navigations] {
            s.remove_doc(doc);
        }
    }

    pub fn remove_group(&mut self, group: GroupId) {
        for s in [&mut self.selections, &mut self.edits, &mut self.navigations] {
            s.remove_group(group);
        }
    }

    pub fn move_group(&mut self, doc: D, from: GroupId, to: GroupId) {
        for s in [&mut self.selections, &mut self.edits, &mut self.navigations] {
            s.move_group(doc, from, to);
        }
    }

    pub fn clear(&mut self) {
        for s in [&mut self.selections, &mut self.edits, &mut self.navigations] {
            s.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(line: u32) -> Sel {
        Sel {
            anchor: (line, 1),
            head: (line, 1),
        }
    }

    fn pane(line: u32) -> Pane<u32> {
        Pane::Text {
            group: GroupId(1),
            doc: 1,
            sel: at(line),
        }
    }

    #[test]
    fn notifications_during_a_navigation_do_not_change_the_stack() {
        let mut s = NavStack::<u32>::new(Filter::Global);
        s.notify_navigation(pane(1), Some(Reason::User));
        s.navigating = true;
        s.notify_navigation(pane(500), Some(Reason::User));
        assert_eq!(s.len(), 1, "a far selection is not added");
        assert_eq!(s.current().unwrap().sel, Some(at(1)));
        s.navigating = false;
        // The state followed the navigation: a nearby selection replaces the entry.
        s.notify_navigation(pane(502), Some(Reason::User));
        assert_eq!(s.len(), 1);
        assert_eq!(s.current().unwrap().sel, Some(at(502)));
    }

    #[test]
    fn the_flag_is_cleared_when_the_callback_panics() {
        let mut s = NavStack::<u32>::new(Filter::Global);
        s.notify_navigation(pane(1), Some(Reason::User));
        s.notify_navigation(pane(100), Some(Reason::User));
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            s.go_back(pane(100), &mut |_| panic!("open failed"));
        }));
        assert!(result.is_err());
        assert!(!s.is_navigating());
    }
}
