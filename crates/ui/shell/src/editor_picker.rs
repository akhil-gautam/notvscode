//! The editor switcher: Ctrl+Tab and Show All Editors (VS Code's `edt`, `edt active ` and
//! `edt mru ` quick access). The rows are the open editors (`doGetEditorPickItems`); opened
//! by a chord, releasing its modifier accepts the active row (quick navigate).
use crate::{
    documents::DocId,
    quick_input::{QuickKind, file_glyph},
    workbench::Workbench,
};
use gpui::{App, AppContext, Context, Window};
use nv_command::{Args, CommandId, CommandMeta, Registry};
use nv_icons::Icon;
use nv_palette::{Glyph, ItemButton, QuickNavigate, QuickPickItem, ReleaseKey};
use nv_workspace::{
    GroupId,
    quick_pick::{compare_anything, matches_fuzzy},
};
use std::{collections::HashMap, rc::Rc};

/// `JA.PREFIX`: the active group's editors, most recently used first.
pub const ACTIVE_PREFIX: &str = "edt active ";
/// `jq.PREFIX`: every group's editors, by appearance.
pub const ALL_PREFIX: &str = "edt ";
/// `lH.PREFIX`: every editor, most recently used first.
pub const MRU_PREFIX: &str = "edt mru ";
/// nls 7795, the row shown when no editor matches.
pub const NO_EDITORS: &str = "No matching editors";
/// nls 7791, the tooltip of a row's close button.
pub const CLOSE_EDITOR: &str = "Close Editor";

/// Which editors a picker lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    ActiveGroupMru,
    AllByAppearance,
    AllMru,
}

impl Scope {
    pub fn prefix(self) -> &'static str {
        match self {
            Scope::ActiveGroupMru => ACTIVE_PREFIX,
            Scope::AllByAppearance => ALL_PREFIX,
            Scope::AllMru => MRU_PREFIX,
        }
    }
}

/// The scope a quick access query names, and the text after the prefix. The longer prefixes
/// are tried first: `edt ` starts the others.
pub fn scope_of_query(query: &str) -> Option<(Scope, &str)> {
    [Scope::ActiveGroupMru, Scope::AllMru, Scope::AllByAppearance]
        .into_iter()
        .find_map(|s| Some((s, query.strip_prefix(s.prefix())?)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditorRow {
    pub group: GroupId,
    pub doc: DocId,
}

/// The open picker: its rows, one per shown item (none for the "No matching editors" row).
pub struct EditorPick {
    pub scope: Scope,
    pub rows: Vec<EditorRow>,
}

/// When each tab was last made the active one, across groups (the order of
/// `editorService.getEditors(MOST_RECENTLY_ACTIVE)`). Bounded by the open tabs.
#[derive(Default)]
pub struct Activations {
    tick: u64,
    at: HashMap<(GroupId, DocId), u64>,
}

impl Activations {
    pub fn bump(&mut self, group: GroupId, doc: DocId) {
        self.tick += 1;
        self.at.insert((group, doc), self.tick);
    }

    pub fn get(&self, group: GroupId, doc: DocId) -> u64 {
        self.at.get(&(group, doc)).copied().unwrap_or(0)
    }

    /// Forget the tabs that closed.
    pub fn retain(&mut self, live: impl Fn(GroupId, DocId) -> bool) {
        self.at.retain(|(g, d), _| live(*g, *d));
    }
}

/// The rows of `scope` in their order, before any filter.
pub fn editor_rows(wb: &Workbench, scope: Scope) -> Vec<EditorRow> {
    let groups = wb.groups.groups();
    match scope {
        Scope::ActiveGroupMru => {
            let g = wb.groups.active_group();
            g.mru()
                .iter()
                .map(|&doc| EditorRow { group: g.id, doc })
                .collect()
        }
        Scope::AllByAppearance => groups
            .iter()
            .flat_map(|g| {
                g.tabs().iter().map(|t| EditorRow {
                    group: g.id,
                    doc: t.doc,
                })
            })
            .collect(),
        Scope::AllMru => {
            let mut rows: Vec<(u64, usize, usize, EditorRow)> = Vec::new();
            for (gi, g) in groups.iter().enumerate() {
                for (pos, &doc) in g.mru().iter().enumerate() {
                    let tick = wb.activations.get(g.id, doc);
                    rows.push((tick, pos, gi, EditorRow { group: g.id, doc }));
                }
            }
            rows.sort_by_key(|(tick, pos, gi, _)| (std::cmp::Reverse(*tick), *pos, *gi));
            rows.into_iter().map(|r| r.3).collect()
        }
    }
}

/// The release key of a chord: its first modifier of Ctrl, Alt, Cmd, Shift.
pub fn release_key_of(m: &gpui::Modifiers) -> Option<ReleaseKey> {
    if m.control {
        Some(ReleaseKey::Control)
    } else if m.alt {
        Some(ReleaseKey::Alt)
    } else if m.platform {
        Some(ReleaseKey::Command)
    } else if m.shift {
        Some(ReleaseKey::Shift)
    } else {
        None
    }
}

fn release_key_name(k: ReleaseKey) -> &'static str {
    match k {
        ReleaseKey::Control => "control",
        ReleaseKey::Alt => "alt",
        ReleaseKey::Command => "command",
        ReleaseKey::Shift => "shift",
    }
}

fn parse_release_key(name: &str) -> Option<ReleaseKey> {
    Some(match name {
        "control" => ReleaseKey::Control,
        "alt" => ReleaseKey::Alt,
        "command" => ReleaseKey::Command,
        "shift" => ReleaseKey::Shift,
        _ => return None,
    })
}

const QUICK_OPEN_COMMANDS: [&str; 4] = [
    "workbench.action.quickOpenPreviousRecentlyUsedEditorInGroup",
    "workbench.action.quickOpenLeastRecentlyUsedEditorInGroup",
    "workbench.action.quickOpenPreviousRecentlyUsedEditor",
    "workbench.action.quickOpenLeastRecentlyUsedEditor",
];

/// The arguments a keybinding gives the switcher commands: the key whose release accepts.
/// Run from the palette they have none and the picker needs an Enter.
pub fn keybinding_args(command: &str, modifiers: &gpui::Modifiers, args: &Args) -> Option<Args> {
    if !QUICK_OPEN_COMMANDS.contains(&command) || !args.0.is_null() {
        return None;
    }
    let key = release_key_of(modifiers)?;
    Some(Args(
        serde_json::json!({ "releaseKey": release_key_name(key) }),
    ))
}

impl Workbench {
    /// The items and rows for `scope` filtered by `filter`: with a filter the editors that
    /// match by label or description, grouped by group and by `compareAnything` within it;
    /// a group label above each group when there are several groups.
    pub(crate) fn editor_pick_items(
        &self,
        scope: Scope,
        filter: &str,
        cx: &App,
    ) -> (Vec<QuickPickItem>, Vec<EditorRow>) {
        let filter = filter.trim();
        let mut shown: Vec<(EditorRow, QuickPickItem)> = Vec::new();
        for row in editor_rows(self, scope) {
            let Some(doc) = self.doc(row.doc) else {
                continue;
            };
            let Some(gi) = self.groups.index_of_group(row.group) else {
                continue;
            };
            let label = doc.file_name();
            let description = doc.description();
            let label_match = matches_fuzzy(filter, &label);
            let description_match = description
                .as_deref()
                .and_then(|d| matches_fuzzy(filter, d));
            if label_match.is_none() && description_match.is_none() {
                continue;
            }
            let preview = self.groups.groups()[gi]
                .tabs()
                .iter()
                .find(|t| t.doc == row.doc)
                .is_some_and(|t| t.preview);
            let dirty = doc.is_dirty(cx);
            // `close-dirty` shares `circle-filled`'s glyph (U+EA71).
            let icon = if dirty {
                Icon::CircleFilled
            } else {
                Icon::Close
            };
            shown.push((
                row,
                QuickPickItem {
                    icon: doc.path.as_deref().and_then(|p| file_glyph(p, 13., cx)),
                    label_highlights: label_match.unwrap_or_default(),
                    description_highlights: description_match.unwrap_or_default(),
                    label,
                    description: description.filter(|d| !d.is_empty()),
                    italic: preview,
                    strikethrough: doc.deleted,
                    button: Some(ItemButton {
                        glyph: Glyph {
                            font_family: nv_icons::FONT_FAMILY.into(),
                            character: char::from_u32(icon.codepoint()).unwrap_or(' '),
                            size: 16.,
                            color: None,
                            keeps_color: false,
                        },
                        tooltip: CLOSE_EDITOR.into(),
                    }),
                    ..QuickPickItem::default()
                },
            ));
        }
        if !filter.is_empty() {
            // `_getPicks`: by group, then by how well the label matches.
            let lower = filter.to_lowercase();
            let order = |g: GroupId| self.groups.index_of_group(g).unwrap_or(usize::MAX);
            shown.sort_by(|(a, ia), (b, ib)| {
                order(a.group)
                    .cmp(&order(b.group))
                    .then_with(|| compare_anything(&ia.label, &ib.label, &lower))
            });
        }
        if self.groups.groups().len() > 1 {
            let mut last = None;
            for (row, item) in &mut shown {
                if last != Some(row.group) {
                    let n = self.groups.index_of_group(row.group).map_or(0, |i| i + 1);
                    item.separator = Some(format!("Group {n}"));
                    last = Some(row.group);
                }
            }
        }
        shown.into_iter().map(|(row, item)| (item, row)).unzip()
    }

    /// `workbench.action.showAllEditors` and the Ctrl+Tab family. Opened by a chord
    /// (`quick_navigate`), the row after the active one is focused (`activate_last`: the
    /// last row) and releasing the key opens it.
    pub fn show_editor_picker(
        &mut self,
        scope: Scope,
        quick_navigate: Option<ReleaseKey>,
        activate_last: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pick = EditorPick {
            scope,
            rows: Vec::new(),
        };
        self.show_quick("", QuickKind::Editors(pick), window, cx);
        let Some(q) = &self.quick else { return };
        q.picker.update(cx, |p, cx| {
            p.set_tooltip(Rc::new(|text, cx| {
                cx.new(|_| crate::code_actions::ReasonTip(text.to_string()))
                    .into()
            }));
            let n = p.items().len();
            let at = if activate_last {
                n.saturating_sub(1)
            } else if quick_navigate.is_some() {
                1.min(n.saturating_sub(1))
            } else {
                0
            };
            p.set_active(Some(at), cx);
            p.set_quick_navigate(
                quick_navigate.map(|release_modifier| QuickNavigate { release_modifier }),
            );
        });
    }

    pub(crate) fn refresh_editor_pick(&mut self, query: &str, cx: &mut Context<Self>) {
        let Some(QuickKind::Editors(pick)) = self.quick.as_ref().map(|q| &q.kind) else {
            return;
        };
        let (items, rows) = self.editor_pick_items(pick.scope, query, cx);
        let items = if items.is_empty() {
            vec![QuickPickItem::new(NO_EDITORS)]
        } else {
            items
        };
        if let Some(QuickKind::Editors(pick)) = self.quick.as_mut().map(|q| &mut q.kind) {
            pick.rows = rows;
        }
        if let Some(q) = &self.quick {
            q.picker.update(cx, |p, cx| p.set_items(items, Some(0), cx));
        }
    }

    /// The editor of `row`, if the picker's snapshot still holds it.
    pub(crate) fn picked_editor(&self, row: usize) -> Option<EditorRow> {
        match &self.quick.as_ref()?.kind {
            QuickKind::Editors(p) => p.rows.get(row).copied(),
            QuickKind::Access(a) => match a.rows.get(row)? {
                crate::quick_open::AccessRow::Editor(r) => Some(*r),
                _ => None,
            },
            _ => None,
        }
    }

    /// Enter on a row: that editor becomes the active one of its group.
    pub(crate) fn activate_editor_row(
        &mut self,
        row: EditorRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(gi) = self.groups.index_of_group(row.group) else {
            return;
        };
        let Some(tab) = self.groups.groups()[gi].index_of(row.doc) else {
            return;
        };
        self.activate(gi, tab, window, cx);
    }

    /// A row's close button: the editor closes and the picker stays, on the same row.
    pub(crate) fn close_picked_editor(
        &mut self,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(r) = self.picked_editor(row) else {
            return;
        };
        let Some(gi) = self.groups.index_of_group(r.group) else {
            return;
        };
        let Some(picker) = self.quick.as_ref().map(|q| q.picker.clone()) else {
            return;
        };
        let (query, active) = {
            let p = picker.read(cx);
            (p.query(cx), p.active())
        };
        self.close(gi, r.doc, window, cx);
        // A closed editor's tab can have taken the focus: the picker keeps it.
        if self.quick.as_ref().map(|q| &q.picker) == Some(&picker) {
            picker.update(cx, |p, cx| p.focus(window, cx));
            self.refresh_quick(query, cx);
            picker.update(cx, |p, cx| p.set_active(active, cx));
        }
    }

    /// `quickOpenNavigateNext/PreviousInEditorPicker`.
    fn editor_picker_step(&mut self, next: bool, cx: &mut Context<Self>) {
        if let Some(q) = &self.quick {
            q.picker.update(cx, |p, cx| {
                if next {
                    p.select_next(cx)
                } else {
                    p.select_previous(cx)
                }
            });
        }
    }

    /// `inEditorsPicker`: the open quick input lists editors.
    pub(crate) fn sync_editors_picker_key(&mut self) {
        let on = match self.quick.as_ref().map(|q| &q.kind) {
            Some(QuickKind::Editors(_)) => true,
            Some(QuickKind::Access(a)) => a.mode == crate::quick_open::AccessMode::Editors,
            _ => false,
        };
        self.context.set_bool("inEditorsPicker", on);
    }

    /// The window's modifier keys changed: a picker opened by a chord accepts on release.
    pub fn on_modifiers_changed(
        &mut self,
        ev: &gpui::ModifiersChangedEvent,
        cx: &mut Context<Self>,
    ) {
        self.inlay_hints_modifiers(ev.modifiers, cx);
        // The split button shows its alternate action while Alt is held.
        if self.alt_held != ev.modifiers.alt {
            self.alt_held = ev.modifiers.alt;
            cx.notify();
        }
        if let Some(q) = &self.quick {
            q.picker
                .update(cx, |p, cx| p.modifiers_changed(&ev.modifiers, cx));
        }
    }
}

pub(crate) fn register_editor_picker_commands(reg: &mut Registry<crate::globals::AppHandler>) {
    type Reg = Registry<crate::globals::AppHandler>;
    fn quick(reg: &mut Reg, id: &'static str, title: &'static str, scope: Scope, last: bool) {
        reg.register(
            CommandMeta {
                id: CommandId(id),
                title,
                category: Some("View"),
            },
            Rc::new(move |args: &Args, _window, cx| {
                let key = args
                    .get::<String>("releaseKey")
                    .and_then(|k| parse_release_key(&k));
                Workbench::update_active(cx, move |wb, window, cx| {
                    wb.show_editor_picker(scope, key, last, window, cx)
                })
            }),
        )
        .expect("unique");
    }
    quick(
        reg,
        QUICK_OPEN_COMMANDS[0],
        "Quick Open Previous Recently Used Editor in Group",
        Scope::ActiveGroupMru,
        false,
    );
    quick(
        reg,
        QUICK_OPEN_COMMANDS[1],
        "Quick Open Least Recently Used Editor in Group",
        Scope::ActiveGroupMru,
        true,
    );
    quick(
        reg,
        QUICK_OPEN_COMMANDS[2],
        "Quick Open Previous Recently Used Editor",
        Scope::AllMru,
        false,
    );
    quick(
        reg,
        QUICK_OPEN_COMMANDS[3],
        "Quick Open Least Recently Used Editor",
        Scope::AllMru,
        true,
    );
    fn show(reg: &mut Reg, id: &'static str, title: &'static str, scope: Scope) {
        crate::commands::register_on_workbench(reg, id, title, Some("View"), move |wb, w, cx| {
            wb.show_editor_picker(scope, None, false, w, cx)
        });
    }
    // VS Code files this one under File.
    crate::commands::register_on_workbench(
        reg,
        "workbench.action.showAllEditors",
        "Show All Editors By Appearance",
        Some("File"),
        |wb, w, cx| wb.show_editor_picker(Scope::AllByAppearance, None, false, w, cx),
    );
    show(
        reg,
        "workbench.action.showAllEditorsByMostRecentlyUsed",
        "Show All Editors By Most Recently Used",
        Scope::AllMru,
    );
    show(
        reg,
        "workbench.action.showEditorsInActiveGroup",
        "Show Editors in Active Group By Most Recently Used",
        Scope::ActiveGroupMru,
    );
    crate::commands::register_on_workbench(
        reg,
        "workbench.action.quickOpenNavigateNextInEditorPicker",
        "Navigate Next in Quick Open",
        None,
        |wb, _, cx| wb.editor_picker_step(true, cx),
    );
    crate::commands::register_on_workbench(
        reg,
        "workbench.action.quickOpenNavigatePreviousInEditorPicker",
        "Navigate Previous in Quick Open",
        None,
        |wb, _, cx| wb.editor_picker_step(false, cx),
    );
}
