//! Splitting editor groups, layout presets and the group commands on the 2D editor grid:
//! VS Code's `workbench.action.splitEditor*`, `editorLayout*`, `newGroup*`, join, move and
//! duplicate group, the focus family, arrange (expand, maximize, distribute), flip layout and
//! close all groups. The pure parts (the preset table, the direction and sizing settings,
//! the join and move orders) come first.
use crate::{
    commands::meta,
    globals::AppHandler,
    groups::{Target, register as command, register_targeted},
    workbench::Workbench,
};
use gpui::{Context, Window};
use nv_command::Registry;
use nv_workspace::{
    Arrange,
    grid::{Axis, Direction, Layout, Sizing},
};

/// The editor title's maximize toggle while a group is maximized: `toggled.title` of
/// `toggleMaximizeEditorGroup` and its `screen-full` icon.
pub const UNMAXIMIZE_TITLE: &str = "Unmaximize Group";
pub const UNMAXIMIZE_ICON: nv_icons::Icon = nv_icons::Icon::ScreenFull;

/// `(command id, title, layout JSON)` of the eight layout presets, in the bundle's order.
pub const PRESETS: [(&str, &str, &str); 8] = [
    (
        "workbench.action.editorLayoutSingle",
        "Single Column Editor Layout",
        r#"{"orientation":0,"groups":[{}]}"#,
    ),
    (
        "workbench.action.editorLayoutTwoColumns",
        "Two Columns Editor Layout",
        r#"{"orientation":0,"groups":[{},{}]}"#,
    ),
    (
        "workbench.action.editorLayoutThreeColumns",
        "Three Columns Editor Layout",
        r#"{"orientation":0,"groups":[{},{},{}]}"#,
    ),
    (
        "workbench.action.editorLayoutTwoRows",
        "Two Rows Editor Layout",
        r#"{"orientation":1,"groups":[{},{}]}"#,
    ),
    (
        "workbench.action.editorLayoutThreeRows",
        "Three Rows Editor Layout",
        r#"{"orientation":1,"groups":[{},{},{}]}"#,
    ),
    (
        "workbench.action.editorLayoutTwoByTwoGrid",
        "Grid Editor Layout (2x2)",
        r#"{"orientation":0,"groups":[{"groups":[{},{}]},{"groups":[{},{}]}]}"#,
    ),
    (
        "workbench.action.editorLayoutTwoColumnsBottom",
        "Two Columns Bottom Editor Layout",
        r#"{"orientation":1,"groups":[{},{"groups":[{},{}]}]}"#,
    ),
    (
        "workbench.action.editorLayoutTwoRowsRight",
        "Two Rows Right Editor Layout",
        r#"{"orientation":0,"groups":[{},{"groups":[{},{}]}]}"#,
    ),
];

/// The layout of the preset command `id`.
pub fn preset_layout(id: &str) -> Option<Layout> {
    let (_, _, json) = PRESETS.iter().find(|(preset, _, _)| *preset == id)?;
    serde_json::from_str(json).ok()
}

/// `workbench.editor.openSideBySideDirection`: `down` splits downwards, anything else to the
/// right.
pub fn side_by_side_direction(setting: Option<&str>) -> Direction {
    match setting {
        Some("down") => Direction::Down,
        _ => Direction::Right,
    }
}

/// The editor title's split button: its icon and the command a click runs. Alt swaps both for
/// the alternate action's (`MenuEntryActionViewItem` with an `alt` action).
pub fn split_button(direction: Direction, alt: bool) -> (nv_icons::Icon, &'static str) {
    let icon = if (direction == Direction::Down) != alt {
        nv_icons::Icon::SplitVertical
    } else {
        nv_icons::Icon::SplitHorizontal
    };
    (
        icon,
        if alt {
            "workbench.action.splitEditorOrthogonal"
        } else {
            "workbench.action.splitEditor"
        },
    )
}

/// What Split Editor Orthogonal uses: the other one.
pub fn orthogonal_direction(setting: Option<&str>) -> Direction {
    match side_by_side_direction(setting) {
        Direction::Right => Direction::Down,
        _ => Direction::Right,
    }
}

/// `workbench.editor.splitSizing`.
pub fn sizing_from(setting: Option<&str>) -> Sizing {
    match setting {
        Some("distribute") => Sizing::Distribute,
        Some("split") => Sizing::Split,
        _ => Sizing::Auto,
    }
}

/// Join Editor Group with Next Group looks for a neighbour in this order.
pub const JOIN_ORDER: [Direction; 4] = [
    Direction::Right,
    Direction::Down,
    Direction::Left,
    Direction::Up,
];

/// The neighbours Move Editor Group tries: the command's direction, then the two on the other
/// axis (Up before Down, Left before Right).
pub fn move_candidates(dir: Direction) -> [Direction; 3] {
    match dir {
        Direction::Left | Direction::Right => [dir, Direction::Up, Direction::Down],
        Direction::Up | Direction::Down => [dir, Direction::Left, Direction::Right],
    }
}

impl Workbench {
    fn string_setting(&self, key: &str) -> Option<String> {
        self.settings
            .value(key)
            .as_ref()
            .and_then(|v| v.as_str())
            .map(str::to_string)
    }

    /// `workbench.editor.splitSizing`.
    pub fn split_sizing(&self) -> Sizing {
        sizing_from(
            self.string_setting("workbench.editor.splitSizing")
                .as_deref(),
        )
    }

    /// Hand the configured `workbench.editor.splitSizing` to the groups, which apply it when a
    /// group closes (`getSplitSizingStyle` in `removeGroup`).
    pub(crate) fn sync_split_sizing(&mut self) {
        let sizing = self.split_sizing();
        self.groups.set_split_sizing(sizing);
    }

    /// The split button's icon now.
    pub fn split_button_icon(&self) -> nv_icons::Icon {
        split_button(self.side_by_side(), self.alt_held).0
    }

    /// The direction Split Editor goes.
    pub fn side_by_side(&self) -> Direction {
        side_by_side_direction(
            self.string_setting("workbench.editor.openSideBySideDirection")
                .as_deref(),
        )
    }

    fn orthogonal(&self) -> Direction {
        orthogonal_direction(
            self.string_setting("workbench.editor.openSideBySideDirection")
                .as_deref(),
        )
    }

    /// `eJi`: a new group beside `target.group` showing a copy of its editor (the source keeps
    /// it), focused. A diff or pane tab cannot be drawn twice: it moves when its group has
    /// other tabs.
    pub(crate) fn split_group(
        &mut self,
        target: Target,
        dir: Direction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let single = target.doc.filter(|d| self.has_single_view(*d));
        let source = self.groups.groups().get(target.group).map(|g| g.id);
        let at = self.groups.split(
            target.group,
            dir,
            self.split_sizing(),
            target.doc.filter(|d| Some(*d) != single),
        );
        if let (Some(doc), Some(source)) = (single, source)
            && let Some(from) = self.groups.index_of_group(source)
            && self.groups.groups()[from].tabs().len() > 1
        {
            self.groups.move_to_group(doc, from, at, None);
        }
        self.focus_active_editor(w, cx);
    }

    /// `newGroupLeft` / `Right` / `Above` / `Below`: an empty group beside the active one,
    /// focused.
    pub(crate) fn new_group(&mut self, dir: Direction, w: &mut Window, cx: &mut Context<Self>) {
        // `r = hasFocus(editor part) || activeElement === body; activateGroup(a); r &&
        // a.focus()`: the new group is active either way, but only takes the keyboard focus
        // when the editor part had it (or nothing did).
        let had_focus = self.focused_sized_part(w, cx).is_none();
        let active = self.groups.active_index();
        let at = self.groups.add_group(active, dir, self.split_sizing());
        self.groups.focus_group(at);
        if had_focus {
            self.focus_active_editor(w, cx);
        } else {
            self.sync_views(w, cx);
            cx.notify();
        }
    }

    /// `joinTwoGroups`: the group's tabs go to the end of its first neighbour (right, below,
    /// left, above), and the group closes.
    pub(crate) fn join_two_groups(&mut self, group: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.sync_split_sizing();
        for dir in JOIN_ORDER {
            if let Some(other) = self
                .groups
                .find_group(group, dir, false)
                .filter(|o| *o != group)
            {
                self.groups.merge_group(group, other);
                break;
            }
        }
        self.focus_active_editor(w, cx);
    }

    /// `joinAllGroups`: every other group merges into the active one, most recently active
    /// first.
    pub(crate) fn join_all_groups(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.sync_split_sizing();
        self.groups.merge_all(self.groups.active_index());
        self.focus_active_editor(w, cx);
    }

    /// `moveActiveEditorGroup*`: the group is re-inserted on the `dir` side of the first
    /// neighbour found; nothing happens without one.
    pub(crate) fn move_active_group(
        &mut self,
        dir: Direction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active = self.groups.active_index();
        let Some(neighbour) = move_candidates(dir)
            .into_iter()
            .find_map(|cand| self.groups.find_group(active, cand, false))
        else {
            return;
        };
        let at = self
            .groups
            .move_group(active, neighbour, dir, self.split_sizing());
        self.groups.focus_group(at);
        self.focus_active_editor(w, cx);
    }

    /// `duplicateActiveEditorGroup*`: a new group on the `dir` side holding the same tabs,
    /// focused.
    pub(crate) fn duplicate_active_group(
        &mut self,
        dir: Direction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active = self.groups.active_index();
        let at = self
            .groups
            .copy_group(active, active, dir, self.split_sizing());
        self.groups.focus_group(at);
        self.focus_active_editor(w, cx);
    }

    /// `focus{Left,Right,Above,Below}Group`: the neighbour on that side, wrapping around the
    /// edge or staying put.
    pub(crate) fn focus_group_towards(
        &mut self,
        dir: Direction,
        wrap: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active = self.groups.active_index();
        let to = self.groups.find_group(active, dir, wrap).unwrap_or(active);
        self.focus_group(to, w, cx);
    }

    /// `layoutEditorGroups`: rebuild the grid as `layout` says; the groups beyond its count
    /// merge into the last one kept and no tab is lost.
    pub fn apply_editor_layout(&mut self, layout: &Layout, w: &mut Window, cx: &mut Context<Self>) {
        self.groups.apply_layout(layout);
        self.focus_active_editor(w, cx);
    }

    /// `arrangeGroups`, with the side bars hidden first for the `...HideSidebar` commands
    /// (Maximize Editor Group and Hide Side Bars does nothing without an open editor).
    pub fn arrange_groups(
        &mut self,
        how: Arrange,
        hide_side_bars: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if hide_side_bars {
            // `activeEditor &&`: the active group's editor, not any group's.
            if how == Arrange::Maximize && self.groups.active_doc().is_none() {
                return;
            }
            self.leave_aux_maximized(cx);
            self.hide_sidebar(w, cx);
            self.set_aux_visible(false, w, cx);
        }
        let active = self.groups.active_index();
        self.groups.arrange(how, active);
        cx.notify();
    }

    /// `toggleMaximizeEditorGroup`: needs another group, or a maximized one to leave.
    pub fn toggle_maximize_group(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        if self.groups.len() > 1 || self.groups.is_maximized() {
            let active = self.groups.active_index();
            self.groups.toggle_maximize(active);
            cx.notify();
        }
    }

    /// `closeAllGroups`: one confirmation for the dirty editors, every editor closes (pinned
    /// ones too) and the groups collapse into one empty group.
    pub fn close_all_groups(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.close_all_editors_then(w, cx, |wb, w, cx| {
            wb.sync_split_sizing();
            wb.groups.merge_all(wb.groups.active_index());
            wb.focus_active_editor(w, cx);
        });
    }

    /// `toggleEditorGroupLayout`: columns become rows and back.
    fn flip_layout(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let flipped = match self.groups.grid().axis() {
            Axis::Vertical => Axis::Horizontal,
            Axis::Horizontal => Axis::Vertical,
        };
        self.groups.set_orientation(flipped);
        self.focus_active_editor(w, cx);
    }
}

/// The nls strings of the bundle (`workbench.desktop.main.js`).
pub(crate) fn register(reg: &mut Registry<AppHandler>) {
    register_targeted(
        reg,
        meta("workbench.action.splitEditor", "Split Editor", "View"),
        |wb, target, w, cx| {
            let dir = wb.side_by_side();
            wb.split_group(target, dir, w, cx)
        },
    );
    register_targeted(
        reg,
        meta(
            "workbench.action.splitEditorOrthogonal",
            "Split Editor Orthogonal",
            "View",
        ),
        |wb, target, w, cx| {
            let dir = wb.orthogonal();
            wb.split_group(target, dir, w, cx)
        },
    );
    for (id, title, dir) in [
        (
            "workbench.action.splitEditorUp",
            "Split Editor Up",
            Direction::Up,
        ),
        (
            "workbench.action.splitEditorDown",
            "Split Editor Down",
            Direction::Down,
        ),
        (
            "workbench.action.splitEditorLeft",
            "Split Editor Left",
            Direction::Left,
        ),
        (
            "workbench.action.splitEditorRight",
            "Split Editor Right",
            Direction::Right,
        ),
    ] {
        register_targeted(reg, meta(id, title, "View"), move |wb, target, w, cx| {
            wb.split_group(target, dir, w, cx)
        });
    }
    for (id, title, _) in PRESETS {
        register_preset(reg, id, title);
    }
    for (id, title, dir) in [
        (
            "workbench.action.newGroupLeft",
            "New Editor Group to the Left",
            Direction::Left,
        ),
        (
            "workbench.action.newGroupRight",
            "New Editor Group to the Right",
            Direction::Right,
        ),
        (
            "workbench.action.newGroupAbove",
            "New Editor Group Above",
            Direction::Up,
        ),
        (
            "workbench.action.newGroupBelow",
            "New Editor Group Below",
            Direction::Down,
        ),
    ] {
        command(reg, id, title, move |wb, w, cx| wb.new_group(dir, w, cx));
    }
    // `run(accessor, {groupId})`: the group named by the context, else the active one.
    reg.register(
        meta(
            "workbench.action.joinTwoGroups",
            "Join Editor Group with Next Group",
            "View",
        ),
        std::rc::Rc::new(|args: &nv_command::Args, _window, cx| {
            let args = args.clone();
            Workbench::update_active(cx, move |wb, w, cx| {
                let group = match args.get::<u32>("groupId") {
                    Some(id) => wb.groups.index_of_group(nv_workspace::GroupId(id)),
                    None => args
                        .get::<usize>("group")
                        .filter(|g| *g < wb.groups.len())
                        .or(Some(wb.groups.active_index())),
                };
                if let Some(group) = group {
                    wb.join_two_groups(group, w, cx);
                }
            })
        }),
    )
    .expect("unique");
    command(
        reg,
        "workbench.action.joinAllGroups",
        "Join All Editor Groups",
        |wb, w, cx| wb.join_all_groups(w, cx),
    );
    for (id, title, dir) in [
        (
            "workbench.action.moveActiveEditorGroupLeft",
            "Move Editor Group Left",
            Direction::Left,
        ),
        (
            "workbench.action.moveActiveEditorGroupRight",
            "Move Editor Group Right",
            Direction::Right,
        ),
        (
            "workbench.action.moveActiveEditorGroupUp",
            "Move Editor Group Up",
            Direction::Up,
        ),
        (
            "workbench.action.moveActiveEditorGroupDown",
            "Move Editor Group Down",
            Direction::Down,
        ),
    ] {
        command(reg, id, title, move |wb, w, cx| {
            wb.move_active_group(dir, w, cx)
        });
    }
    for (id, title, dir) in [
        (
            "workbench.action.duplicateActiveEditorGroupLeft",
            "Duplicate Editor Group Left",
            Direction::Left,
        ),
        (
            "workbench.action.duplicateActiveEditorGroupRight",
            "Duplicate Editor Group Right",
            Direction::Right,
        ),
        (
            "workbench.action.duplicateActiveEditorGroupUp",
            "Duplicate Editor Group Up",
            Direction::Up,
        ),
        (
            "workbench.action.duplicateActiveEditorGroupDown",
            "Duplicate Editor Group Down",
            Direction::Down,
        ),
    ] {
        command(reg, id, title, move |wb, w, cx| {
            wb.duplicate_active_group(dir, w, cx)
        });
    }
    for (id, title, dir) in [
        (
            "workbench.action.focusLeftGroup",
            "Focus Left Editor Group",
            Direction::Left,
        ),
        (
            "workbench.action.focusRightGroup",
            "Focus Right Editor Group",
            Direction::Right,
        ),
        (
            "workbench.action.focusAboveGroup",
            "Focus Editor Group Above",
            Direction::Up,
        ),
        (
            "workbench.action.focusBelowGroup",
            "Focus Editor Group Below",
            Direction::Down,
        ),
    ] {
        command(reg, id, title, move |wb, w, cx| {
            wb.focus_group_towards(dir, true, w, cx)
        });
    }
    // Not in the palette, no keys: they stay put at the edge.
    for (id, dir) in [
        (
            "workbench.action.focusLeftGroupWithoutWrap",
            Direction::Left,
        ),
        (
            "workbench.action.focusRightGroupWithoutWrap",
            Direction::Right,
        ),
        ("workbench.action.focusAboveGroupWithoutWrap", Direction::Up),
        (
            "workbench.action.focusBelowGroupWithoutWrap",
            Direction::Down,
        ),
    ] {
        command(reg, id, id, move |wb, w, cx| {
            wb.focus_group_towards(dir, false, w, cx)
        });
    }
    command(
        reg,
        "workbench.action.navigateEditorGroups",
        "Navigate Between Editor Groups",
        |wb, w, cx| {
            let next = (wb.groups.active_index() + 1) % wb.groups.len();
            wb.focus_group(next, w, cx)
        },
    );
    command(
        reg,
        "workbench.action.focusActiveEditorGroup",
        "Focus Active Editor Group",
        |wb, w, cx| {
            let active = wb.groups.active_index();
            wb.focus_group(active, w, cx)
        },
    );
    command(
        reg,
        "workbench.action.evenEditorWidths",
        "Reset Editor Group Sizes",
        |wb, w, cx| wb.arrange_groups(Arrange::Distribute, false, w, cx),
    );
    command(
        reg,
        "workbench.action.minimizeOtherEditors",
        "Expand Editor Group",
        |wb, w, cx| {
            if wb.groups.len() > 1 {
                wb.arrange_groups(Arrange::Expand, false, w, cx)
            }
        },
    );
    command(
        reg,
        "workbench.action.minimizeOtherEditorsHideSidebar",
        "Expand Editor Group and Hide Side Bars",
        |wb, w, cx| wb.arrange_groups(Arrange::Expand, true, w, cx),
    );
    command(
        reg,
        "workbench.action.maximizeEditorHideSidebar",
        "Maximize Editor Group and Hide Side Bars",
        |wb, w, cx| wb.arrange_groups(Arrange::Maximize, true, w, cx),
    );
    command(
        reg,
        "workbench.action.toggleEditorWidths",
        "Toggle Editor Group Sizes",
        |wb, _, cx| {
            let active = wb.groups.active_index();
            wb.groups.toggle_expand(active);
            cx.notify();
        },
    );
    command(
        reg,
        "workbench.action.toggleMaximizeEditorGroup",
        "Toggle Maximize Editor Group",
        |wb, w, cx| wb.toggle_maximize_group(w, cx),
    );
    crate::commands::register_on_workbench(
        reg,
        "workbench.action.toggleEditorGroupLayout",
        "Toggle Vertical/Horizontal Editor Layout",
        None,
        |wb, w, cx| wb.flip_layout(w, cx),
    );
    command(
        reg,
        "workbench.action.closeAllGroups",
        "Close All Editor Groups",
        |wb, w, cx| wb.close_all_groups(w, cx),
    );
}

fn register_preset(reg: &mut Registry<AppHandler>, id: &'static str, title: &'static str) {
    command(reg, id, title, move |wb, w, cx| {
        if let Some(layout) = preset_layout(id) {
            wb.apply_editor_layout(&layout, w, cx)
        }
    });
}
