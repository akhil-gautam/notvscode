//! Editor groups and their tabs, headless: VS Code's `EditorGroupModel` (preview tabs, open
//! position, most-recently-used activation on close) and the editor grid reduced to one row
//! of side-by-side groups (split right, focus by index, move between groups, empty groups
//! closing themselves). Documents are opaque ids; the shell owns the documents.
use std::fmt::Debug;

/// Minimum share of the row a group keeps when resized.
pub const MIN_GROUP_FRACTION: f32 = 0.05;
/// Groups whose sizes differ by at most this share of the row count as equal (VS Code
/// `areViewsDistributed` allows 2px; this is 2px of a 1000px row).
const DISTRIBUTED_EPSILON: f32 = 0.002;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GroupId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tab<D> {
    pub doc: D,
    /// Preview (italic) tab: replaced by the next preview open (`workbench.editor.enablePreview`).
    pub preview: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenMode {
    Preview,
    Pinned,
}

#[derive(Clone, Debug)]
pub struct Group<D> {
    pub id: GroupId,
    tabs: Vec<Tab<D>>,
    active: Option<usize>,
    /// Most recently active first.
    mru: Vec<D>,
    /// The first `sticky` tabs are pinned (VS Code's sticky editors): they stay left of every
    /// other tab.
    sticky: usize,
}

impl<D: Copy + PartialEq + Debug> Group<D> {
    fn new(id: GroupId) -> Self {
        Self {
            id,
            tabs: Vec::new(),
            active: None,
            mru: Vec::new(),
            sticky: 0,
        }
    }

    /// How many tabs, from the left, are pinned.
    pub fn sticky_count(&self) -> usize {
        self.sticky
    }
    /// Whether the tab at `index` is pinned.
    pub fn is_sticky(&self, index: usize) -> bool {
        index < self.sticky
    }

    /// `EditorGroupModel.stick`: the tab becomes permanent and moves to the end of the pinned
    /// region.
    fn stick(&mut self, doc: D) {
        let Some(i) = self.index_of(doc) else { return };
        self.tabs[i].preview = false;
        if self.is_sticky(i) {
            return;
        }
        self.move_tab_raw(i, self.sticky);
        self.sticky += 1;
    }

    /// `EditorGroupModel.unstick`: the tab moves to the start of the unpinned ones.
    fn unstick(&mut self, doc: D) {
        let Some(i) = self.index_of(doc) else { return };
        if !self.is_sticky(i) {
            return;
        }
        self.sticky -= 1;
        self.move_tab_raw(i, self.sticky);
    }

    /// Move the tab at `from` to `to` (after it is taken out), keeping the active tab.
    fn move_tab_raw(&mut self, from: usize, to: usize) {
        let active_doc = self.active_doc();
        let tab = self.tabs.remove(from);
        let to = to.min(self.tabs.len());
        self.tabs.insert(to, tab);
        self.active = active_doc.and_then(|d| self.index_of(d));
    }

    pub fn tabs(&self) -> &[Tab<D>] {
        &self.tabs
    }
    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }
    pub fn active_index(&self) -> Option<usize> {
        self.active
    }
    pub fn active_doc(&self) -> Option<D> {
        self.active.map(|i| self.tabs[i].doc)
    }
    pub fn index_of(&self, doc: D) -> Option<usize> {
        self.tabs.iter().position(|t| t.doc == doc)
    }
    pub fn contains(&self, doc: D) -> bool {
        self.index_of(doc).is_some()
    }
    pub fn preview_index(&self) -> Option<usize> {
        // A pinned tab is permanent: whatever marks it preview, a preview open leaves it be.
        self.tabs
            .iter()
            .enumerate()
            .position(|(i, t)| t.preview && !self.is_sticky(i))
    }
    /// Most recently active first.
    pub fn mru(&self) -> &[D] {
        &self.mru
    }

    fn set_active(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        self.active = Some(index);
        let doc = self.tabs[index].doc;
        self.mru.retain(|d| *d != doc);
        self.mru.insert(0, doc);
    }

    /// Open per `EditorGroupModel.openEditor`: an open doc is activated (and pinned when
    /// opened pinned); a new tab goes right of the active tab, and a preview open closes
    /// the old preview tab wherever it is. Returns the doc a preview replaced.
    fn open(&mut self, doc: D, mode: OpenMode) -> Option<D> {
        self.open_at(doc, mode, None, false)
    }

    /// [`Group::open`] with a new tab at `index` (`None`: right of the active tab), the
    /// index counted before a replaced preview closes. As in `openEditor`, a tab opened
    /// `sticky`, or at an index inside the pinned region, is pinned (and so permanent) and
    /// goes no further right than the end of that region; any other goes right of it.
    fn open_at(&mut self, doc: D, mode: OpenMode, index: Option<usize>, sticky: bool) -> Option<D> {
        let make_sticky = sticky || index.is_some_and(|i| self.is_sticky(i));
        if let Some(i) = self.index_of(doc) {
            if mode == OpenMode::Pinned || make_sticky {
                self.tabs[i].preview = false;
            }
            self.set_active(i);
            if make_sticky {
                self.stick(doc);
            }
            return None;
        }
        let mode = if make_sticky { OpenMode::Pinned } else { mode };
        let tab = Tab {
            doc,
            preview: mode == OpenMode::Preview,
        };
        let wanted = index.unwrap_or_else(|| self.active.map_or(self.tabs.len(), |a| a + 1));
        let mut at = if make_sticky {
            wanted.min(self.sticky)
        } else {
            wanted.max(self.sticky)
        }
        .min(self.tabs.len());
        let mut replaced = None;
        if mode == OpenMode::Preview
            && let Some(p) = self.preview_index()
        {
            // The old preview closes, so a target past it moves one left.
            if p < at {
                at -= 1;
            }
            let old = self.tabs.remove(p).doc;
            self.mru.retain(|d| *d != old);
            replaced = Some(old);
        }
        self.tabs.insert(at, tab);
        if make_sticky {
            self.sticky += 1;
        }
        self.set_active(at);
        replaced
    }

    /// Remove `doc`; if it was active, the most recently used remaining tab becomes active.
    fn close(&mut self, doc: D) -> bool {
        let Some(i) = self.index_of(doc) else {
            return false;
        };
        let was_active = self.active == Some(i);
        if self.is_sticky(i) {
            self.sticky -= 1;
        }
        self.tabs.remove(i);
        self.mru.retain(|d| *d != doc);
        if self.tabs.is_empty() {
            self.active = None;
        } else if was_active {
            let next = self
                .mru
                .first()
                .and_then(|d| self.index_of(*d))
                .unwrap_or(i.min(self.tabs.len() - 1));
            self.set_active(next);
        } else if let Some(a) = self.active {
            self.active = Some(if a > i { a - 1 } else { a });
        }
        true
    }
}

#[derive(Clone, Debug)]
pub struct EditorGroups<D> {
    groups: Vec<Group<D>>,
    /// Share of the row each group takes (sums to 1).
    sizes: Vec<f32>,
    active: usize,
    /// Most recently active group first (VS Code `GroupsOrder.MOST_RECENTLY_ACTIVE`).
    group_mru: Vec<GroupId>,
    next_id: u32,
}

impl<D: Copy + PartialEq + Debug> Default for EditorGroups<D> {
    fn default() -> Self {
        Self::new()
    }
}

impl<D: Copy + PartialEq + Debug> EditorGroups<D> {
    /// One empty group.
    pub fn new() -> Self {
        Self {
            groups: vec![Group::new(GroupId(1))],
            sizes: vec![1.0],
            active: 0,
            group_mru: vec![GroupId(1)],
            next_id: 2,
        }
    }

    pub fn groups(&self) -> &[Group<D>] {
        &self.groups
    }
    pub fn sizes(&self) -> &[f32] {
        &self.sizes
    }
    pub fn len(&self) -> usize {
        self.groups.len()
    }
    /// Never true: there is always at least one group.
    pub fn is_empty(&self) -> bool {
        false
    }
    pub fn active_index(&self) -> usize {
        self.active
    }
    pub fn active_group(&self) -> &Group<D> {
        &self.groups[self.active]
    }
    pub fn active_doc(&self) -> Option<D> {
        self.active_group().active_doc()
    }
    pub fn index_of_group(&self, id: GroupId) -> Option<usize> {
        self.groups.iter().position(|g| g.id == id)
    }
    /// Whether any group shows `doc` (the shell drops documents shown nowhere).
    pub fn is_open(&self, doc: D) -> bool {
        self.groups.iter().any(|g| g.contains(doc))
    }

    fn group_mut(&mut self, index: usize) -> Option<&mut Group<D>> {
        self.groups.get_mut(index)
    }

    /// Make group `index` the active one, first in the group MRU.
    fn set_active_group(&mut self, index: usize) {
        self.active = index;
        let id = self.groups[index].id;
        self.group_mru.retain(|g| *g != id);
        self.group_mru.insert(0, id);
    }

    /// Open `doc` in group `group` (the active group when `None`) and focus that group.
    /// Returns a doc that a preview open replaced.
    pub fn open(&mut self, doc: D, mode: OpenMode, group: Option<usize>) -> Option<D> {
        let index = group
            .filter(|g| *g < self.groups.len())
            .unwrap_or(self.active);
        self.set_active_group(index);
        self.groups[index].open(doc, mode)
    }

    /// [`EditorGroups::open`] with the tab at `index` (`None`: right of the active tab) and
    /// pinned when `sticky`: how Reopen Closed Editor puts a tab back.
    pub fn open_at(
        &mut self,
        doc: D,
        mode: OpenMode,
        group: Option<usize>,
        index: Option<usize>,
        sticky: bool,
    ) -> Option<D> {
        let at = group
            .filter(|g| *g < self.groups.len())
            .unwrap_or(self.active);
        self.set_active_group(at);
        self.groups[at].open_at(doc, mode, index, sticky)
    }

    /// `workbench.action.keepEditor`, or an edit to a preview document: pin it everywhere.
    pub fn pin(&mut self, doc: D) {
        for g in &mut self.groups {
            if let Some(i) = g.index_of(doc) {
                g.tabs[i].preview = false;
            }
        }
    }

    /// `workbench.action.pinEditor`: `doc` becomes a pinned tab of `group`.
    pub fn stick(&mut self, group: usize, doc: D) {
        if let Some(g) = self.group_mut(group) {
            g.stick(doc);
        }
    }

    /// `workbench.action.unpinEditor`.
    pub fn unstick(&mut self, group: usize, doc: D) {
        if let Some(g) = self.group_mut(group) {
            g.unstick(doc);
        }
    }

    /// Click a tab.
    pub fn activate(&mut self, group: usize, tab: usize) {
        if let Some(g) = self.group_mut(group)
            && tab < g.tabs.len()
        {
            g.set_active(tab);
            self.set_active_group(group);
        }
    }

    /// Close `doc` in `group`. An emptied group other than the last one closes
    /// (`workbench.editor.closeEmptyGroups`).
    pub fn close(&mut self, group: usize, doc: D) -> bool {
        let Some(g) = self.group_mut(group) else {
            return false;
        };
        if !g.close(doc) {
            return false;
        }
        if g.is_empty() && self.groups.len() > 1 {
            self.remove_group(group);
        }
        true
    }

    /// `workbench.action.closeEditorsInGroup` / `closeGroup`: every tab goes and the group
    /// closes unless it is the only one. Returns the closed docs.
    pub fn close_group(&mut self, group: usize) -> Vec<D> {
        let Some(g) = self.group_mut(group) else {
            return Vec::new();
        };
        let docs: Vec<D> = g.tabs.drain(..).map(|t| t.doc).collect();
        g.sticky = 0;
        g.active = None;
        g.mru.clear();
        if self.groups.len() > 1 {
            self.remove_group(group);
        }
        docs
    }

    /// VS Code `areViewsDistributed`: every group has the same size.
    fn are_distributed(&self) -> bool {
        let (min, max) = self
            .sizes
            .iter()
            .fold((f32::MAX, f32::MIN), |(lo, hi), s| (lo.min(*s), hi.max(*s)));
        max - min <= DISTRIBUTED_EPSILON
    }

    /// `workbench.editor.splitSizing: "auto"`: equal groups are distributed evenly again;
    /// otherwise the removed group's share goes to its left neighbour (the right one for
    /// the first group). Removing the active group activates the most recently active
    /// remaining one (VS Code `doRemoveEmptyGroup`).
    fn remove_group(&mut self, index: usize) {
        let distributed = self.are_distributed();
        let id = self.groups.remove(index).id;
        self.group_mru.retain(|g| *g != id);
        let size = self.sizes.remove(index);
        if distributed {
            self.even_sizes();
        } else {
            let neighbour = index.saturating_sub(1).min(self.sizes.len() - 1);
            self.sizes[neighbour] += size;
        }
        if self.active == index {
            let next = self
                .group_mru
                .first()
                .and_then(|id| self.index_of_group(*id))
                .unwrap_or(index.min(self.groups.len() - 1));
            self.set_active_group(next);
        } else if self.active > index {
            self.active -= 1;
        }
    }

    /// `workbench.editor.splitSizing: "auto"`: equal groups are distributed evenly again;
    /// otherwise the new group takes half of the group it splits from (the one on its left,
    /// or the first group when inserted at 0).
    fn insert_group(&mut self, at: usize) -> usize {
        let id = GroupId(self.next_id);
        self.next_id += 1;
        let at = at.min(self.groups.len());
        let distributed = self.are_distributed();
        let from = at.saturating_sub(1).min(self.sizes.len() - 1);
        let half = self.sizes[from] / 2.0;
        self.sizes[from] = half;
        self.sizes.insert(at, half);
        self.groups.insert(at, Group::new(id));
        if self.active >= at && self.groups.len() > 1 {
            self.active += 1;
        }
        self.group_mru.push(id);
        // Halving a group already at its minimum would leave two groups too narrow to
        // resize: VS Code's grid takes the space from the other groups instead.
        if distributed || half < MIN_GROUP_FRACTION {
            self.even_sizes();
        }
        at
    }

    /// `workbench.action.splitEditor` (Cmd+\): a new group right of the active one showing
    /// the active document, focused. Without an active document the new group is empty.
    pub fn split_right(&mut self) -> usize {
        let doc = self.active_doc();
        let at = self.insert_group(self.active + 1);
        self.set_active_group(at);
        if let Some(doc) = doc {
            self.groups[at].open(doc, OpenMode::Pinned);
        }
        at
    }

    /// `workbench.action.splitEditorLeft`: a new group left of the active one showing the active
    /// document, focused. Without an active document the new group is empty.
    pub fn split_left(&mut self) -> usize {
        let doc = self.active_doc();
        let at = self.insert_group(self.active);
        self.set_active_group(at);
        if let Some(doc) = doc {
            self.groups[at].open(doc, OpenMode::Pinned);
        }
        at
    }

    /// A tab's Split Right / Split Left: a new group beside `group` showing `doc`, focused. The
    /// source group keeps all its tabs and its active one. `None` when the group or doc is not
    /// there.
    pub fn split_doc_copy(&mut self, group: usize, doc: D, right: bool) -> Option<usize> {
        if !self.groups.get(group)?.contains(doc) {
            return None;
        }
        let at = self.insert_group(if right { group + 1 } else { group });
        self.set_active_group(at);
        self.groups[at].open(doc, OpenMode::Pinned);
        Some(at)
    }

    /// Split for a shell that shows each document in one group only: a new group right of
    /// the active one, focused. The active document moves into it when its group has other
    /// tabs; otherwise the new group starts empty.
    pub fn split_right_moving(&mut self) -> usize {
        let from = self.active;
        let doc = self.active_doc();
        let at = self.insert_group(from + 1);
        self.set_active_group(at);
        if let Some(doc) = doc
            && self.groups[from].tabs.len() > 1
        {
            self.move_to_group(doc, from, at, None);
        }
        at
    }

    /// `workbench.action.splitEditorLeft` for a shell that shows each document in one group
    /// only: a new group left of the active one, focused. The active document moves into it
    /// when its group has other tabs; otherwise the new group starts empty.
    pub fn split_left_moving(&mut self) -> usize {
        let from = self.active;
        let doc = self.active_doc();
        let at = self.insert_group(from);
        self.set_active_group(at);
        if let Some(doc) = doc
            && self.groups[from + 1].tabs.len() > 1
        {
            self.move_to_group(doc, from + 1, at, None);
        }
        at
    }

    /// Split with `doc` of `group` (a tab's Split Left / Right): like
    /// [`split_right_moving`](Self::split_right_moving) and
    /// [`split_left_moving`](Self::split_left_moving), but for that tab, and the group it
    /// leaves keeps its own active tab. `None` when the group or doc is not there.
    pub fn split_doc(&mut self, group: usize, doc: D, right: bool) -> Option<usize> {
        if !self.groups.get(group)?.contains(doc) {
            return None;
        }
        let at = self.insert_group(if right { group + 1 } else { group });
        let from = if right { group } else { group + 1 };
        self.set_active_group(at);
        if self.groups[from].tabs.len() > 1 {
            self.move_to_group(doc, from, at, None);
        }
        Some(at)
    }

    /// `workbench.action.moveEditorToLeftGroup` / `RightGroup`: `doc` of `group` moves to
    /// the neighbouring group on that side, a new one when there is none.
    pub fn move_to_side(&mut self, group: usize, doc: D, right: bool) {
        if group >= self.groups.len() || !self.groups[group].contains(doc) {
            return;
        }
        let (from, to) = if right {
            let to = if group + 1 < self.groups.len() {
                group + 1
            } else {
                self.insert_group(group + 1)
            };
            (group, to)
        } else if group > 0 {
            (group, group - 1)
        } else {
            let to = self.insert_group(0);
            (1, to)
        };
        self.move_to_group(doc, from, to, None)
    }

    /// `workbench.action.focus{First,Second,…}EditorGroup` (Cmd+1…): the group at `index`,
    /// or a new empty group right of the last when `index` is one past the end.
    pub fn focus_group(&mut self, index: usize) -> bool {
        if index < self.groups.len() {
            self.set_active_group(index);
            return true;
        }
        if index == self.groups.len() {
            let at = self.insert_group(index);
            self.set_active_group(at);
            return true;
        }
        false
    }

    /// Drag a tab within its group to `to`, its place afterwards (`EditorGroupModel.moveEditor`):
    /// a tab dragged into the pinned region is pinned, and a pinned one dragged out of it is
    /// unpinned. A moved preview tab becomes permanent.
    pub fn move_tab(&mut self, group: usize, from: usize, to: usize) {
        let Some(g) = self.group_mut(group) else {
            return;
        };
        if from >= g.tabs.len() {
            return;
        }
        let to = to.min(g.tabs.len() - 1);
        if to == from {
            return;
        }
        // `sticky` is the index of the last pinned tab in VS Code (`isSticky(i) = i <= sticky`),
        // so in counts a slot pins only when it is inside the region (`to < sticky`) and
        // unpins when it is past it (`to >= sticky`): landing on the first unpinned slot
        // changes nothing.
        if g.is_sticky(from) {
            if to >= g.sticky {
                g.sticky -= 1;
            }
        } else if to < g.sticky {
            g.sticky += 1;
        }
        // `doMoveEditorInsideGroup` pins the moved editor: it is permanent from here on.
        g.tabs[from].preview = false;
        g.move_tab_raw(from, to);
    }

    /// Drag a tab to another group (at `index`), or `workbench.action.moveEditorToNextGroup`.
    /// The doc moves, becomes active there, and an emptied source group closes. It arrives
    /// permanent, as VS Code's `doMoveEditorAcrossGroups` opens it (`pinned: true`, "always
    /// pin moved editor"), so the target's preview stays; a pinned tab arrives pinned too.
    pub fn move_to_group(&mut self, doc: D, from: usize, to: usize, index: Option<usize>) {
        if from == to || from >= self.groups.len() || to >= self.groups.len() {
            return;
        }
        // A pinned tab stays pinned (`doMoveOrCopyEditorAcrossGroups`: `sticky: isSticky`).
        let sticky = self.groups[from]
            .index_of(doc)
            .is_some_and(|i| self.groups[from].is_sticky(i));
        if !self.groups[from].close(doc) {
            return;
        }
        self.groups[to].open_at(doc, OpenMode::Pinned, index, sticky);
        self.set_active_group(to);
        if self.groups[from].is_empty() && self.groups.len() > 1 {
            self.remove_group(from);
        }
    }

    /// Ctrl+Cmd+Right: move the active document to the next group, creating one if needed.
    /// A lone tab in the last group moves into a new group and its own group closes, as in
    /// VS Code (the result differs only in the group's id).
    pub fn move_active_to_next_group(&mut self) {
        let Some(doc) = self.active_doc() else {
            return;
        };
        let from = self.active;
        let to = if from + 1 < self.groups.len() {
            from + 1
        } else {
            self.insert_group(from + 1)
        };
        self.move_to_group(doc, from, to, None)
    }

    /// `workbench.action.nextEditor` / `previousEditor`: the next tab in the group, then the
    /// first tab of the next group, wrapping around.
    pub fn cycle_editor(&mut self, forward: bool) {
        let g = &self.groups[self.active];
        if let Some(a) = g.active {
            let next = if forward { a + 1 } else { a.wrapping_sub(1) };
            if next < g.tabs.len() {
                self.groups[self.active].set_active(next);
                return;
            }
        }
        let n = self.groups.len();
        for step in 1..=n {
            let gi = if forward {
                (self.active + step) % n
            } else {
                (self.active + n - step) % n
            };
            let len = self.groups[gi].tabs.len();
            if len > 0 {
                self.groups[gi].set_active(if forward { 0 } else { len - 1 });
                self.set_active_group(gi);
                return;
            }
        }
    }

    /// Drag the sash after group `index` by `delta` (a share of the row). Each of the two
    /// groups keeps [`MIN_GROUP_FRACTION`], or half of their total when that is less.
    pub fn resize(&mut self, index: usize, delta: f32) {
        if index + 1 >= self.sizes.len() || delta.is_nan() {
            return;
        }
        let total = self.sizes[index] + self.sizes[index + 1];
        let lo = MIN_GROUP_FRACTION.min(total / 2.0);
        let hi = (total - MIN_GROUP_FRACTION).max(lo);
        let left = (self.sizes[index] + delta).clamp(lo, hi);
        self.sizes[index] = left;
        self.sizes[index + 1] = total - left;
    }

    /// Restore the groups' shares of the row (a saved layout): scaled to sum to 1, each at
    /// least [`MIN_GROUP_FRACTION`] (the others give up the difference). A list of another
    /// length, or with a share that is not a finite number, is ignored.
    pub fn set_sizes(&mut self, shares: &[f32]) {
        let n = shares.len();
        let total: f32 = shares.iter().map(|s| s.max(0.0)).sum();
        if n != self.sizes.len()
            || !shares.iter().all(|s| s.is_finite())
            || total <= f32::EPSILON
            || !total.is_finite()
            || MIN_GROUP_FRACTION * n as f32 >= 1.0
        {
            return;
        }
        let mut sizes: Vec<f32> = shares.iter().map(|s| s.max(0.0) / total).collect();
        // Pin what is below the minimum and share what is left among the rest; that can push
        // another below it, so go until none is.
        let mut pinned = vec![false; n];
        loop {
            let low = (0..n).find(|&i| !pinned[i] && sizes[i] < MIN_GROUP_FRACTION);
            let Some(low) = low else { break };
            pinned[low] = true;
            let fixed = pinned.iter().filter(|p| **p).count() as f32 * MIN_GROUP_FRACTION;
            let free: f32 = (0..n).filter(|&i| !pinned[i]).map(|i| sizes[i]).sum();
            let scale = if free > f32::EPSILON {
                (1.0 - fixed) / free
            } else {
                0.0
            };
            for i in 0..n {
                sizes[i] = if pinned[i] {
                    MIN_GROUP_FRACTION
                } else {
                    sizes[i] * scale
                };
            }
        }
        self.sizes = sizes;
    }

    /// Double-click a sash: every group gets the same share.
    pub fn even_sizes(&mut self) {
        let n = self.sizes.len() as f32;
        self.sizes.iter_mut().for_each(|s| *s = 1.0 / n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pinned tab wrongly marked preview (no public call builds one) is never what a preview
    /// open replaces, and `sticky` stays the number of pinned tabs.
    #[test]
    fn a_preview_open_never_replaces_a_pinned_tab() {
        let mut g = EditorGroups::<char>::new();
        g.open('p', OpenMode::Pinned, None);
        g.open('a', OpenMode::Pinned, None);
        g.stick(0, 'p');
        g.group_mut(0).unwrap().tabs[0].preview = true;
        assert_eq!(g.groups()[0].sticky_count(), 1);
        assert_eq!(g.groups()[0].preview_index(), None);
        assert_eq!(g.open('q', OpenMode::Preview, None), None);
        assert_eq!(g.open('r', OpenMode::Preview, None), Some('q'));
        let docs: Vec<char> = g.groups()[0].tabs().iter().map(|t| t.doc).collect();
        assert!(docs.contains(&'p'), "the pinned tab survived: {docs:?}");
        assert_eq!(g.groups()[0].sticky_count(), 1);
        assert!(g.groups()[0].is_sticky(g.groups()[0].index_of('p').unwrap()));
    }
}
