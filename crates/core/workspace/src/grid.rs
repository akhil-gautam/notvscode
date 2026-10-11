//! The editor grid, headless: VS Code's `Grid` / `GridView` / `SplitView` reduced to the part
//! the editor groups need. A tree of branches and leaves (one leaf per group); a branch lays
//! its children along one axis and the axes alternate with depth; every child owns a share
//! of its branch's extent. Placement is computed on events (a structural change, a container
//! resize), never per frame: [`Grid::layout`] with an unchanged size returns at once.
//!
//! No document type, no gpui: the groups are [`GroupId`]s.
use crate::groups::GroupId;
use serde::{Deserialize, Serialize};

/// Editor group minimum size (`EditorPart` `minimumWidth` / `minimumHeight`).
pub const MIN_GROUP_WIDTH: f32 = 220.;
pub const MIN_GROUP_HEIGHT: f32 = 70.;
/// A container that was never laid out.
const DEFAULT_WIDTH: f32 = 1000.;
const DEFAULT_HEIGHT: f32 = 800.;
/// `areViewsDistributed`: sizes within this many px count as equal.
const DISTRIBUTED_PX: f32 = 2.;
/// Edges closer than this coincide.
const EDGE: f32 = 0.5;

/// Revisions are unique across grids, so a cache keyed on one never mistakes a rebuilt grid
/// for the one it saw.
static NEXT_REVISION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_revision() -> u64 {
    NEXT_REVISION.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// The direction a branch lays its children along. `Horizontal` is side by side (editor
/// orientation 0), `Vertical` stacked (editor orientation 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

impl Axis {
    pub fn other(self) -> Axis {
        match self {
            Axis::Horizontal => Axis::Vertical,
            Axis::Vertical => Axis::Horizontal,
        }
    }
    /// The editor layout's `orientation`.
    pub fn orientation(self) -> u8 {
        match self {
            Axis::Horizontal => 0,
            Axis::Vertical => 1,
        }
    }
    fn min_extent(self) -> f32 {
        match self {
            Axis::Horizontal => MIN_GROUP_WIDTH,
            Axis::Vertical => MIN_GROUP_HEIGHT,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Up = 0,
    Down = 1,
    Left = 2,
    Right = 3,
}

impl Direction {
    /// `sXi`: Up and Down stack, Left and Right sit side by side.
    pub fn axis(self) -> Axis {
        match self {
            Direction::Up | Direction::Down => Axis::Vertical,
            Direction::Left | Direction::Right => Axis::Horizontal,
        }
    }
    /// Up and Left insert before the reference.
    fn leading(self) -> bool {
        matches!(self, Direction::Up | Direction::Left)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sizing {
    Auto,
    Distribute,
    Split,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// A sash: the line after child `index` of the branch at `path`.
#[derive(Clone, Debug, PartialEq)]
pub struct SashSpec {
    /// Child indices from the root to the branch.
    pub path: Vec<usize>,
    pub index: usize,
    /// The branch's axis.
    pub axis: Axis,
    /// The line the sash sits on (zero thickness; the hit area is centred on it).
    pub rect: Rect,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub orientation: u8,
    pub groups: Vec<LayoutGroup>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct LayoutGroup {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groups: Option<Vec<LayoutGroup>>,
}

/// How many groups a layout holds (its leaves).
pub fn leaf_count(layout: &Layout) -> usize {
    fn count(entries: &[LayoutGroup]) -> usize {
        entries
            .iter()
            .map(|e| match &e.groups {
                Some(g) if !g.is_empty() => count(g),
                _ => 1,
            })
            .sum()
    }
    count(&layout.groups)
}

#[derive(Clone, Debug)]
enum Node {
    Leaf(GroupId),
    Branch(Vec<Child>),
}

#[derive(Clone, Debug)]
struct Child {
    node: Node,
    /// Share of the parent's extent along its axis (the shares of a branch sum to 1).
    share: f32,
    /// Placement from the last layout, ignoring maximize.
    rect: Rect,
}

impl Child {
    fn leaf(id: GroupId, share: f32) -> Child {
        Child {
            node: Node::Leaf(id),
            share,
            rect: Rect::default(),
        }
    }
    fn size(&self, axis: Axis) -> f32 {
        match axis {
            Axis::Horizontal => self.rect.w,
            Axis::Vertical => self.rect.h,
        }
    }
}

/// The smallest extent `node` can have along `along`; `axis` is the axis its own children
/// are laid along (ignored for a leaf).
fn min_along(node: &Node, axis: Axis, along: Axis) -> f32 {
    match node {
        Node::Leaf(_) => along.min_extent(),
        Node::Branch(children) => {
            let mins = children
                .iter()
                .map(|c| min_along(&c.node, axis.other(), along));
            if along == axis {
                mins.sum()
            } else {
                mins.fold(0., f32::max)
            }
        }
    }
}

/// The smallest size of a child of a branch laid along `axis`.
fn min_child(child: &Child, axis: Axis) -> f32 {
    min_along(&child.node, axis.other(), axis)
}

fn equalise(list: &mut [Child]) {
    let n = list.len().max(1) as f32;
    for c in list {
        c.share = 1. / n;
    }
}

fn distributed(list: &[Child], axis: Axis) -> bool {
    let (lo, hi) = list.iter().fold((f32::MAX, f32::MIN), |(lo, hi), c| {
        (lo.min(c.size(axis)), hi.max(c.size(axis)))
    });
    list.len() < 2 || hi - lo <= DISTRIBUTED_PX
}

/// Raise the sizes under their minimum to it, taking the difference from the ones above
/// theirs in proportion to what they have spare.
fn clamp_sizes(sizes: &mut [f32], mins: &[f32]) {
    let deficit: f32 = sizes.iter().zip(mins).map(|(s, m)| (m - s).max(0.)).sum();
    if deficit <= 0. {
        return;
    }
    let spare: f32 = sizes.iter().zip(mins).map(|(s, m)| (s - m).max(0.)).sum();
    let take = if spare > 0. {
        (deficit / spare).min(1.)
    } else {
        0.
    };
    for (s, m) in sizes.iter_mut().zip(mins) {
        if *s < *m {
            *s = *m;
        } else {
            *s -= (*s - *m) * take;
        }
    }
}

/// Place `list` (laid along `axis`) in `rect`. With `clamp` the sizes under their minimum are
/// raised and the shares updated; without it the shares are kept as they are (a group added
/// below its minimum stays there until the container changes). A container smaller than the
/// sum of the minimums gives every child its minimum and overflows.
fn layout_list(list: &mut [Child], axis: Axis, rect: Rect, clamp: bool, persist: bool) {
    let n = list.len();
    if n == 0 {
        return;
    }
    let extent = match axis {
        Axis::Horizontal => rect.w,
        Axis::Vertical => rect.h,
    };
    let mins: Vec<f32> = list.iter().map(|c| min_child(c, axis)).collect();
    let overflow = extent < mins.iter().sum::<f32>() - 0.01;
    let mut sizes: Vec<f32> = if overflow {
        mins.clone()
    } else {
        list.iter().map(|c| c.share * extent).collect()
    };
    if !overflow && clamp {
        clamp_sizes(&mut sizes, &mins);
        // A container change draws the clamped sizes but keeps the shares (the bundle's
        // `SplitView.layout` never calls `saveProportions`); structural changes store them.
        if persist && extent > 0. {
            for (c, s) in list.iter_mut().zip(&sizes) {
                c.share = s / extent;
            }
        }
    }
    let mut pos = match axis {
        Axis::Horizontal => rect.x,
        Axis::Vertical => rect.y,
    };
    for (c, size) in list.iter_mut().zip(sizes) {
        c.rect = match axis {
            Axis::Horizontal => Rect {
                x: pos,
                y: rect.y,
                w: size,
                h: rect.h,
            },
            Axis::Vertical => Rect {
                x: rect.x,
                y: pos,
                w: rect.w,
                h: size,
            },
        };
        pos += size;
        let inner = c.rect;
        if let Node::Branch(children) = &mut c.node {
            layout_list(children, axis.other(), inner, clamp, persist);
        }
    }
}

fn find_path(list: &[Child], id: GroupId, path: &mut Vec<usize>) -> bool {
    for (i, c) in list.iter().enumerate() {
        path.push(i);
        match &c.node {
            Node::Leaf(g) if *g == id => return true,
            Node::Branch(children) if find_path(children, id, path) => return true,
            _ => {}
        }
        path.pop();
    }
    false
}

fn leaves(list: &[Child], out: &mut Vec<(GroupId, Rect)>) {
    for c in list {
        match &c.node {
            Node::Leaf(g) => out.push((*g, c.rect)),
            Node::Branch(children) => leaves(children, out),
        }
    }
}

fn find_rect(list: &[Child], id: GroupId) -> Option<Rect> {
    list.iter().find_map(|c| match &c.node {
        Node::Leaf(g) => (*g == id).then_some(c.rect),
        Node::Branch(children) => find_rect(children, id),
    })
}

fn count_leaves(list: &[Child]) -> usize {
    list.iter()
        .map(|c| match &c.node {
            Node::Leaf(_) => 1,
            Node::Branch(children) => count_leaves(children),
        })
        .sum()
}

fn rename(list: &mut [Child], from: GroupId, to: GroupId) {
    for c in list {
        match &mut c.node {
            Node::Leaf(g) => {
                if *g == from {
                    *g = to;
                }
            }
            Node::Branch(children) => rename(children, from, to),
        }
    }
}

fn list_at<'a>(mut list: &'a [Child], path: &[usize]) -> Option<&'a [Child]> {
    for &i in path {
        match &list.get(i)?.node {
            Node::Branch(children) => list = children,
            Node::Leaf(_) => return None,
        }
    }
    Some(list)
}

fn list_at_mut<'a>(mut list: &'a mut Vec<Child>, path: &[usize]) -> Option<&'a mut Vec<Child>> {
    for &i in path {
        let current = list;
        match &mut current.get_mut(i)?.node {
            Node::Branch(children) => list = children,
            Node::Leaf(_) => return None,
        }
    }
    Some(list)
}

fn collect_sashes(list: &[Child], axis: Axis, path: &mut Vec<usize>, out: &mut Vec<SashSpec>) {
    let (Some(first), Some(last)) = (list.first(), list.last()) else {
        return;
    };
    let (x0, y0) = (first.rect.x, first.rect.y);
    let (x1, y1) = (last.rect.x + last.rect.w, last.rect.y + last.rect.h);
    for (index, c) in list.iter().enumerate().take(list.len() - 1) {
        let rect = match axis {
            Axis::Horizontal => Rect {
                x: c.rect.x + c.rect.w,
                y: y0,
                w: 0.,
                h: y1 - y0,
            },
            Axis::Vertical => Rect {
                x: x0,
                y: c.rect.y + c.rect.h,
                w: x1 - x0,
                h: 0.,
            },
        };
        out.push(SashSpec {
            path: path.clone(),
            index,
            axis,
            rect,
        });
    }
    for (i, c) in list.iter().enumerate() {
        if let Node::Branch(children) = &c.node {
            path.push(i);
            collect_sashes(children, axis.other(), path, out);
            path.pop();
        }
    }
}

fn is_expanded_in(list: &[Child], axis: Axis, id: GroupId) -> Option<bool> {
    let at = list.iter().position(|c| match &c.node {
        Node::Leaf(g) => *g == id,
        Node::Branch(children) => contains(children, id),
    })?;
    let others_at_min = list
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != at)
        .all(|(_, c)| c.size(axis) <= min_child(c, axis) + 1.);
    let inner = match &list[at].node {
        Node::Leaf(_) => true,
        Node::Branch(children) => is_expanded_in(children, axis.other(), id).unwrap_or(false),
    };
    Some(others_at_min && inner)
}

fn contains(list: &[Child], id: GroupId) -> bool {
    list.iter().any(|c| match &c.node {
        Node::Leaf(g) => *g == id,
        Node::Branch(children) => contains(children, id),
    })
}

fn expand_in(list: &mut [Child], axis: Axis, id: GroupId) {
    let Some(at) = list.iter().position(|c| match &c.node {
        Node::Leaf(g) => *g == id,
        Node::Branch(children) => contains(children, id),
    }) else {
        return;
    };
    if list.len() > 1 {
        let extent: f32 = list.iter().map(|c| c.size(axis)).sum();
        if extent > 0. {
            let mut sizes: Vec<f32> = list.iter().map(|c| min_child(c, axis)).collect();
            let others: f32 = sizes
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != at)
                .map(|(_, s)| *s)
                .sum();
            sizes[at] = (extent - others).max(sizes[at]);
            let total: f32 = sizes.iter().sum();
            for (c, s) in list.iter_mut().zip(&sizes) {
                c.share = s / total;
            }
        }
    }
    if let Node::Branch(children) = &mut list[at].node {
        expand_in(children, axis.other(), id);
    }
}

fn distribute_all(list: &mut [Child]) {
    equalise(list);
    for c in list {
        if let Node::Branch(children) = &mut c.node {
            distribute_all(children);
        }
    }
}

fn layout_groups(list: &[Child], axis: Axis) -> Vec<LayoutGroup> {
    list.iter()
        .map(|c| LayoutGroup {
            // Whole hundredths of a px: stable text for a saved layout.
            size: Some((f64::from(c.size(axis)) * 100.).round() / 100.),
            groups: match &c.node {
                Node::Leaf(_) => None,
                Node::Branch(children) => Some(layout_groups(children, axis.other())),
            },
        })
        .collect()
}

/// An entry that holds a single child group is that child.
fn resolve(mut entry: &LayoutGroup) -> &LayoutGroup {
    while let Some(groups) = &entry.groups {
        if groups.len() == 1 {
            entry = &groups[0];
        } else {
            break;
        }
    }
    entry
}

fn build_list(
    entries: &[LayoutGroup],
    ids: &mut dyn FnMut(usize) -> GroupId,
    ordinal: &mut usize,
) -> Vec<Child> {
    let sizes: Vec<Option<f64>> = entries.iter().map(|e| e.size).collect();
    let usable = !sizes.is_empty()
        && sizes
            .iter()
            .all(|s| s.is_some_and(|s| s.is_finite() && s > 0.));
    let total: f64 = sizes.iter().map(|s| s.unwrap_or(0.)).sum();
    let n = entries.len().max(1) as f32;
    entries
        .iter()
        .map(|entry| {
            let share = if usable && total > 0. {
                (entry.size.unwrap_or(0.) / total) as f32
            } else {
                1. / n
            };
            let inner = resolve(entry);
            let node = match &inner.groups {
                Some(groups) if groups.len() > 1 => Node::Branch(build_list(groups, ids, ordinal)),
                _ => {
                    let id = ids(*ordinal);
                    *ordinal += 1;
                    Node::Leaf(id)
                }
            };
            Child {
                node,
                share,
                rect: Rect::default(),
            }
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct Grid {
    axis: Axis,
    /// The root's children, laid along `axis`; deeper levels alternate.
    root: Vec<Child>,
    width: f32,
    height: f32,
    maximized: Option<GroupId>,
    revision: u64,
    /// A container size was given (`layout`/`with_container`): structural changes then clamp
    /// every view to its minimum, as `SplitView.addView` -> `relayout` -> `resize` does.
    sized: bool,
}

impl Grid {
    pub fn new(first: GroupId) -> Grid {
        let mut grid = Grid {
            axis: Axis::Horizontal,
            root: vec![Child::leaf(first, 1.)],
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            maximized: None,
            revision: 0,
            sized: false,
        };
        grid.relayout(false);
        grid
    }

    /// Root axis.
    pub fn axis(&self) -> Axis {
        self.axis
    }

    /// `setGroupOrientation`: flips the root axis; every deeper level follows, as the axes
    /// alternate with depth, and every child keeps its share.
    pub fn set_axis(&mut self, axis: Axis) {
        if axis != self.axis {
            self.axis = axis;
            // The flipped proportions may leave a group under its minimum: raise it and keep
            // the clamped shares.
            self.relayout(true);
        }
    }

    /// Bumped whenever a placement may have changed (a cheap cache key for the view).
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Depth-first, appearance order.
    pub fn order(&self) -> Vec<GroupId> {
        let mut all = Vec::new();
        leaves(&self.root, &mut all);
        all.into_iter().map(|(g, _)| g).collect()
    }

    pub fn len(&self) -> usize {
        count_leaves(&self.root)
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    /// Whether two groups sit side by side in some row, as `centerMainEditorLayout` reads
    /// `getLayout()`: with the root laid along x, more than one root child; with the root
    /// stacked, some child branch with more than one group.
    pub fn has_side_by_side(&self) -> bool {
        match self.axis {
            Axis::Horizontal => self.root.len() > 1,
            Axis::Vertical => self
                .root
                .iter()
                .any(|c| matches!(&c.node, Node::Branch(b) if b.len() > 1)),
        }
    }

    /// The narrowest the groups can be drawn: one group's minimum while one fills the
    /// area (maximized), else what every column needs.
    pub fn min_width(&self) -> f32 {
        if self.maximized.is_some() {
            return MIN_GROUP_WIDTH;
        }
        let mins = self
            .root
            .iter()
            .map(|c| min_along(&c.node, self.axis.other(), Axis::Horizontal));
        match self.axis {
            Axis::Horizontal => mins.sum(),
            Axis::Vertical => mins.fold(0., f32::max),
        }
    }

    pub fn contains(&self, id: GroupId) -> bool {
        contains(&self.root, id)
    }

    fn container(&self) -> Rect {
        Rect {
            x: 0.,
            y: 0.,
            w: self.width,
            h: self.height,
        }
    }

    fn axis_at(&self, depth: usize) -> Axis {
        if depth.is_multiple_of(2) {
            self.axis
        } else {
            self.axis.other()
        }
    }

    fn relayout(&mut self, clamp: bool) {
        self.relayout_with(clamp, clamp);
    }

    fn relayout_with(&mut self, clamp: bool, persist: bool) {
        let rect = self.container();
        layout_list(&mut self.root, self.axis, rect, clamp, persist);
        self.revision = next_revision();
    }

    /// Place the groups in a `width` x `height` container. A new size raises groups under
    /// their minimum and keeps proportions otherwise; the same size again does nothing.
    pub fn layout(&mut self, width: f32, height: f32) {
        if !width.is_finite() || !height.is_finite() {
            return;
        }
        let (width, height) = (width.max(0.), height.max(0.));
        let was_sized = std::mem::replace(&mut self.sized, true);
        if was_sized && width == self.width && height == self.height {
            return;
        }
        self.width = width;
        self.height = height;
        self.relayout_with(true, false);
    }

    /// This grid in a container of that size; sizes under a group's minimum are raised to it.
    pub fn with_container(mut self, width: f32, height: f32) -> Grid {
        if width.is_finite() && height.is_finite() {
            self.width = width.max(0.);
            self.height = height.max(0.);
            self.sized = true;
            self.relayout(true);
        }
        self
    }

    pub fn container_size(&self) -> (f32, f32) {
        (self.width, self.height)
    }

    /// `None` when the group is hidden by maximize or unknown.
    pub fn rect(&self, id: GroupId) -> Option<Rect> {
        match self.maximized {
            Some(m) => (m == id).then(|| self.container()),
            None => find_rect(&self.root, id),
        }
    }

    /// Appearance order, groups hidden by maximize omitted.
    pub fn rects(&self) -> Vec<(GroupId, Rect)> {
        match self.maximized {
            Some(m) => vec![(m, self.container())],
            None => {
                let mut all = Vec::new();
                leaves(&self.root, &mut all);
                all
            }
        }
    }

    pub fn sashes(&self) -> Vec<SashSpec> {
        let mut out = Vec::new();
        if self.maximized.is_none() {
            collect_sashes(&self.root, self.axis, &mut Vec::new(), &mut out);
        }
        out
    }

    fn path_of(&self, id: GroupId) -> Option<Vec<usize>> {
        let mut path = Vec::new();
        find_path(&self.root, id, &mut path).then_some(path)
    }

    /// `VS Code`: any structural change leaves maximize.
    pub fn exit_maximize(&mut self) {
        if self.maximized.take().is_some() {
            self.revision = next_revision();
        }
    }

    pub fn maximize(&mut self, id: GroupId) -> bool {
        if self.len() < 2 || !self.contains(id) {
            return false;
        }
        self.maximized = Some(id);
        self.revision = next_revision();
        true
    }

    pub fn maximized(&self) -> Option<GroupId> {
        self.maximized
    }

    /// Insert `new` next to `reference` (`YZo`): into the reference's branch when that lies
    /// along the direction's axis, else the reference becomes a branch of itself and `new`.
    pub fn add(
        &mut self,
        new: GroupId,
        reference: GroupId,
        dir: Direction,
        sizing: Sizing,
    ) -> bool {
        if self.contains(new) {
            return false;
        }
        let Some(mut path) = self.path_of(reference) else {
            return false;
        };
        self.exit_maximize();
        let dir_axis = dir.axis();
        if self.len() == 1 && dir_axis != self.axis {
            self.axis = dir_axis;
        }
        let Some(index) = path.pop() else {
            return false;
        };
        let list_axis = self.axis_at(path.len());
        let Some(list) = list_at_mut(&mut self.root, &path) else {
            return false;
        };
        let was_distributed = distributed(list, list_axis);
        let sizing = match sizing {
            Sizing::Auto if was_distributed => Sizing::Distribute,
            Sizing::Auto => Sizing::Split,
            other => other,
        };
        if list_axis == dir_axis {
            let at = if dir.leading() { index } else { index + 1 };
            let half = list[index].share / 2.;
            if sizing == Sizing::Split {
                list[index].share = half;
            }
            list.insert(at, Child::leaf(new, half));
            if sizing == Sizing::Distribute {
                equalise(list);
            }
        } else {
            let old = std::mem::replace(&mut list[index].node, Node::Branch(Vec::new()));
            let reference_child = Child {
                node: old,
                share: 0.5,
                rect: Rect::default(),
            };
            let new_child = Child::leaf(new, 0.5);
            let pair = if dir.leading() {
                vec![new_child, reference_child]
            } else {
                vec![reference_child, new_child]
            };
            list[index].node = Node::Branch(pair);
            // The reference keeps its size at this level; sizing applies inside the new branch.
        }
        self.relayout(self.sized);
        true
    }

    /// Remove a group (`Grid.removeView`). Refused for the last group or an unknown one.
    pub fn remove(&mut self, id: GroupId, sizing: Sizing) -> bool {
        if self.len() < 2 {
            return false;
        }
        let Some(mut path) = self.path_of(id) else {
            return false;
        };
        self.exit_maximize();
        let Some(index) = path.pop() else {
            return false;
        };
        let list_axis = self.axis_at(path.len());
        let Some(list) = list_at_mut(&mut self.root, &path) else {
            return false;
        };
        let was_distributed = distributed(list, list_axis);
        let removed = list.remove(index);
        if sizing == Sizing::Distribute || (sizing == Sizing::Auto && was_distributed) {
            equalise(list);
        } else {
            // `Grid.removeView` (bundle ~6243569): "split" passes no sizing, so the space goes to
            // the branch's last view; "auto" (not distributed) is `SplitView.removeView`
            // (~2682639): the previous sibling, the next one when the first closes.
            let heir = if sizing == Sizing::Split {
                list.len().checked_sub(1)
            } else {
                Some(index.saturating_sub(1))
            };
            if let Some(heir) = heir.and_then(|i| list.get_mut(i)) {
                heir.share += removed.share;
            }
        }
        if list.len() == 1 {
            self.flatten(&path);
        }
        self.relayout(self.sized);
        true
    }

    /// The branch at `path` (empty: the root) was left with one child: that child takes its
    /// place.
    fn flatten(&mut self, path: &[usize]) {
        let Some((&position, parent_path)) = path.split_last() else {
            // The root.
            if let Some(only) = self.root.pop() {
                match only.node {
                    Node::Leaf(id) => self.root.push(Child::leaf(id, 1.)),
                    Node::Branch(children) => {
                        self.axis = self.axis.other();
                        self.root = children;
                    }
                }
            }
            return;
        };
        let Some(parent) = list_at_mut(&mut self.root, parent_path) else {
            return;
        };
        let share = parent[position].share;
        let Node::Branch(mut inner) =
            std::mem::replace(&mut parent[position].node, Node::Branch(Vec::new()))
        else {
            return;
        };
        let Some(only) = inner.pop() else { return };
        match only.node {
            Node::Leaf(id) => parent[position] = Child::leaf(id, share),
            Node::Branch(children) => {
                // Along the parent's axis again: spliced in.
                parent.remove(position);
                for (k, child) in children.into_iter().enumerate() {
                    let mut child = child;
                    child.share *= share;
                    parent.insert(position + k, child);
                }
            }
        }
    }

    /// Move a group next to another. Within one branch along the direction's axis this only
    /// reorders and keeps every size.
    pub fn move_view(
        &mut self,
        id: GroupId,
        reference: GroupId,
        dir: Direction,
        sizing: Sizing,
    ) -> bool {
        if id == reference || !self.contains(id) || !self.contains(reference) || self.len() < 2 {
            return false;
        }
        let (Some(from), Some(to)) = (self.path_of(id), self.path_of(reference)) else {
            return false;
        };
        let (Some((&i, parent)), Some((&j, parent_to))) = (from.split_last(), to.split_last())
        else {
            return false;
        };
        self.exit_maximize();
        if parent == parent_to && self.axis_at(parent.len()) == dir.axis() {
            let Some(list) = list_at_mut(&mut self.root, parent) else {
                return false;
            };
            let moved = list.remove(i);
            let j = if i < j { j - 1 } else { j };
            let at = if dir.leading() { j } else { j + 1 };
            list.insert(at, moved);
            self.relayout(false);
            return true;
        }
        self.remove(id, sizing) && self.add(id, reference, dir, sizing)
    }

    /// Two groups trade places and keep their sizes.
    pub fn swap(&mut self, a: GroupId, b: GroupId) -> bool {
        if a == b || !self.contains(a) || !self.contains(b) {
            return false;
        }
        self.exit_maximize();
        let spare = GroupId(u32::MAX);
        rename(&mut self.root, a, spare);
        rename(&mut self.root, b, a);
        rename(&mut self.root, spare, b);
        self.relayout(false);
        true
    }

    /// The groups touching `id`'s edge in `dir` (`getNeighborViews`), in appearance order. With
    /// `wrap`, a group at the container's edge looks at the opposite edge.
    pub fn neighbors(&self, id: GroupId, dir: Direction, wrap: bool) -> Vec<GroupId> {
        let mut all = Vec::new();
        leaves(&self.root, &mut all);
        let Some((_, r)) = all.iter().find(|(g, _)| *g == id).copied() else {
            return Vec::new();
        };
        let (cw, ch) = all
            .iter()
            .fold((self.width, self.height), |(w, h), (_, o)| {
                (w.max(o.x + o.w), h.max(o.y + o.h))
            });
        let edge = match dir {
            Direction::Right => {
                let e = r.x + r.w;
                if wrap && e >= cw - EDGE { 0. } else { e }
            }
            Direction::Left => {
                if wrap && r.x <= EDGE {
                    cw
                } else {
                    r.x
                }
            }
            Direction::Down => {
                let e = r.y + r.h;
                if wrap && e >= ch - EDGE { 0. } else { e }
            }
            Direction::Up => {
                if wrap && r.y <= EDGE {
                    ch
                } else {
                    r.y
                }
            }
        };
        let overlap = |a0: f32, a1: f32, b0: f32, b1: f32| a1.min(b1) - a0.max(b0) > EDGE;
        all.into_iter()
            .filter(|(g, o)| {
                if *g == id {
                    return false;
                }
                let facing = match dir {
                    Direction::Right => o.x,
                    Direction::Left => o.x + o.w,
                    Direction::Down => o.y,
                    Direction::Up => o.y + o.h,
                };
                (facing - edge).abs() <= EDGE
                    && match dir.axis() {
                        Axis::Horizontal => overlap(r.y, r.y + r.h, o.y, o.y + o.h),
                        Axis::Vertical => overlap(r.x, r.x + r.w, o.x, o.x + o.w),
                    }
            })
            .map(|(g, _)| g)
            .collect()
    }

    /// `SplitView.resize`: move the sash after child `index` of the branch at `path` by
    /// `delta` px. A positive delta grows the child and shrinks the following ones nearest
    /// first, a negative one grows the next child and shrinks the preceding ones nearest
    /// first, each down to its minimum. Returns the delta applied.
    pub fn drag_sash(&mut self, path: &[usize], index: usize, delta: f32) -> f32 {
        if delta.is_nan() {
            return 0.;
        }
        let axis = self.axis_at(path.len());
        let Some(list) = list_at(&self.root, path) else {
            return 0.;
        };
        if index + 1 >= list.len() {
            return 0.;
        }
        let mut sizes: Vec<f32> = list.iter().map(|c| c.size(axis)).collect();
        let mins: Vec<f32> = list.iter().map(|c| min_child(c, axis)).collect();
        let spare = |range: std::ops::Range<usize>| -> f32 {
            range.map(|j| (sizes[j] - mins[j]).max(0.)).sum()
        };
        let forward = spare(index + 1..sizes.len());
        let backward = spare(0..index + 1);
        let applied = delta.clamp(-backward, forward);
        if applied > 0. {
            sizes[index] += applied;
            let mut left = applied;
            for j in index + 1..sizes.len() {
                let give = (sizes[j] - mins[j]).max(0.).min(left);
                sizes[j] -= give;
                left -= give;
            }
        } else if applied < 0. {
            sizes[index + 1] -= applied;
            let mut left = -applied;
            for j in (0..=index).rev() {
                let give = (sizes[j] - mins[j]).max(0.).min(left);
                sizes[j] -= give;
                left -= give;
            }
        }
        let total: f32 = sizes.iter().sum();
        self.exit_maximize();
        if total > 0.
            && let Some(list) = list_at_mut(&mut self.root, path)
        {
            for (c, s) in list.iter_mut().zip(&sizes) {
                c.share = s / total;
            }
        }
        self.relayout(false);
        applied
    }

    /// `Grid.resizeView(view, {width, height})` by deltas: along each axis the deepest branch
    /// laid along it moves the sash after the view's side (before it, for the last child), so
    /// the neighbours give or take the space nearest first. Returns the (width, height) change
    /// of the view.
    pub fn resize_view(&mut self, id: GroupId, dw: f32, dh: f32) -> (f32, f32) {
        let Some(path) = self.path_of(id) else {
            return (0., 0.);
        };
        let before = self.rect(id).unwrap_or_default();
        for (axis, delta) in [(Axis::Horizontal, dw), (Axis::Vertical, dh)] {
            if delta == 0. || delta.is_nan() {
                continue;
            }
            let level = (0..path.len()).rev().find(|&k| {
                self.axis_at(k) == axis
                    && list_at(&self.root, &path[..k]).is_some_and(|l| l.len() > 1)
            });
            let Some(k) = level else { continue };
            let len = list_at(&self.root, &path[..k]).map_or(0, <[Child]>::len);
            if path[k] + 1 < len {
                self.drag_sash(&path[..k], path[k], delta);
            } else {
                self.drag_sash(&path[..k], path[k] - 1, -delta);
            }
        }
        let after = self.rect(id).unwrap_or_default();
        (after.w - before.w, after.h - before.h)
    }

    /// Double-click a sash: every child of that branch gets the same share.
    pub fn reset_sash(&mut self, path: &[usize]) {
        if let Some(list) = list_at_mut(&mut self.root, path) {
            equalise(list);
            self.relayout(false);
        }
    }

    /// The root children's shares of the container.
    pub fn root_shares(&self) -> Vec<f32> {
        self.root.iter().map(|c| c.share).collect()
    }

    /// Replace the root children's shares (the count must match).
    pub fn set_root_shares(&mut self, shares: &[f32]) {
        if shares.len() == self.root.len() {
            for (c, s) in self.root.iter_mut().zip(shares) {
                c.share = *s;
            }
            self.relayout(false);
        }
    }

    /// Equal shares at every branch.
    pub fn distribute(&mut self) {
        self.exit_maximize();
        distribute_all(&mut self.root);
        self.relayout(false);
    }

    /// At every level the group takes the most it can and its siblings their minimum.
    pub fn expand(&mut self, id: GroupId) {
        self.exit_maximize();
        expand_in(&mut self.root, self.axis, id);
        self.relayout(false);
    }

    pub fn is_sized(&self) -> bool {
        self.sized
    }

    pub fn is_expanded(&self, id: GroupId) -> bool {
        self.len() > 1
            && self.maximized.is_none()
            && is_expanded_in(&self.root, self.axis, id).unwrap_or(false)
    }

    /// `areViewsDistributed` for the branch at `path`.
    pub fn is_distributed(&self, path: &[usize]) -> bool {
        let axis = self.axis_at(path.len());
        list_at(&self.root, path).is_some_and(|list| distributed(list, axis))
    }

    pub fn to_layout(&self) -> Layout {
        Layout {
            orientation: self.axis.orientation(),
            groups: layout_groups(&self.root, self.axis),
        }
    }

    /// Build a grid from a layout, asking `ids` for each leaf in appearance order. Sizes are
    /// read as proportions; anything unusable gives equal shares and malformed input a single
    /// group.
    pub fn from_layout(layout: &Layout, ids: &mut dyn FnMut(usize) -> GroupId) -> Grid {
        let axis = if layout.orientation == 1 {
            Axis::Vertical
        } else {
            Axis::Horizontal
        };
        let mut ordinal = 0;
        let mut root = build_list(&layout.groups, ids, &mut ordinal);
        if root.is_empty() {
            root.push(Child::leaf(ids(0), 1.));
        }
        let mut grid = Grid {
            axis,
            root,
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            maximized: None,
            revision: 0,
            sized: false,
        };
        // A root with a single branch child is that branch.
        while grid.root.len() == 1 && matches!(grid.root[0].node, Node::Branch(_)) {
            grid.flatten(&[]);
        }
        grid.relayout(false);
        grid
    }
}
