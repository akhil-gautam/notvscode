//! The empty-editor watermark (VS Code's `EditorGroupWatermark`): in a group with no editor, a
//! few commands with their keybindings. The entry tables come from the bundle
//! (`data/watermark.tsv`, written by `scripts/gen_watermark.py`), and the metrics are those of
//! its CSS (`tests/fixtures/watermark-css.txt` holds the rules they are asserted against).
//! The letterpress logo is not shipped: its box is drawn, empty.
use gpui::{App, Div, Hsla, InteractiveElement, ParentElement, Styled, div, px};
use nv_palette::{KeybindingLabelStyle, keybinding_label};
use std::sync::OnceLock;

/// `EditorGroupWatermark.MINIMUM_ENTRIES`.
pub const MINIMUM_ENTRIES: usize = 3;
/// `.editor-group-watermark{max-width:272px}`, and 200px when other groups have editors.
pub const MAX_WIDTH: f32 = 272.;
pub const MAX_WIDTH_WITH_EDITORS: f32 = 200.;
/// `.editor-group-watermark{height:calc(100% - 70px)}` when other groups have editors.
pub const HEIGHT_REDUCTION_WITH_EDITORS: f32 = 70.;
/// `.watermark-container{gap:24px}`.
pub const CONTAINER_GAP: f32 = 24.;
/// `.letterpress{max-width:256px}` (a square).
pub const LETTERPRESS_MAX_WIDTH: f32 = 256.;
/// `dl{margin:4px 0}`.
pub const ROW_MARGIN: f32 = 4.;
/// `dd{margin-inline-start:24px}`.
pub const KEYBINDING_MARGIN_START: f32 = 24.;
/// `.editor-group-watermark-toolbar-container{height:35px;padding:0 8px}`.
pub const TOOLBAR_HEIGHT: f32 = 35.;
pub const TOOLBAR_PADDING_X: f32 = 8.;

const TABLE: &str = include_str!("../data/watermark.tsv");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WatermarkEntry {
    pub id: &'static str,
    pub label: &'static str,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum List {
    Window,
    Folder,
    Filler,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Platform {
    All,
    Mac,
    Other,
}

struct Row {
    list: List,
    entry: WatermarkEntry,
    platform: Platform,
}

fn table() -> &'static [Row] {
    static ROWS: OnceLock<Vec<Row>> = OnceLock::new();
    ROWS.get_or_init(|| {
        TABLE
            .lines()
            .filter(|l| !l.starts_with('#') && !l.is_empty())
            .map(|l| {
                let f: Vec<&'static str> = l.split('\t').collect();
                Row {
                    list: match f[0] {
                        "window" => List::Window,
                        "folder" => List::Folder,
                        _ => List::Filler,
                    },
                    entry: WatermarkEntry {
                        id: f[1],
                        label: f[2],
                    },
                    platform: match f[3] {
                        "mac" => Platform::Mac,
                        "other" => Platform::Other,
                        _ => Platform::All,
                    },
                }
            })
            .collect()
    })
}

fn list(which: List, is_mac: bool) -> impl Iterator<Item = WatermarkEntry> {
    table()
        .iter()
        .filter(move |r| r.list == which)
        .filter(move |r| match r.platform {
            Platform::All => true,
            Platform::Mac => is_mac,
            Platform::Other => !is_mac,
        })
        .map(|r| r.entry)
}

/// VS Code `Jj`: a Fisher-Yates shuffle over `Math.random`, or, seeded, over
/// `sin(seed++) * 179426549`'s fraction.
pub fn shuffle<T>(items: &mut [T], seed: Option<u64>) {
    let mut t = seed.map(|s| s as f64);
    let mut state = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0x9E37_79B9, |d| d.as_nanos() as u64)
        | 1;
    let mut next = || match &mut t {
        Some(t) => {
            let i = t.sin() * 179_426_549.;
            *t += 1.;
            i - i.floor()
        }
        None => {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f64 / (1u64 << 53) as f64
        }
    };
    for k in (1..items.len()).rev() {
        let i = (next() * (k + 1) as f64).floor() as usize;
        items.swap(k, i);
    }
}

/// The entries the watermark lists: the window's table (no folder) or the folder's, those whose
/// command is registered and bound (`registered_with_keybinding`), and, if fewer than
/// [`MINIMUM_ENTRIES`] survive, shuffled fillers (filtered the same way) up to that many.
pub fn watermark_entries(
    has_folder: bool,
    is_mac: bool,
    registered_with_keybinding: &dyn Fn(&str) -> bool,
    shuffle_seed: Option<u64>,
) -> Vec<WatermarkEntry> {
    let main = if has_folder {
        List::Folder
    } else {
        List::Window
    };
    let mut entries: Vec<WatermarkEntry> = list(main, is_mac)
        .filter(|e| registered_with_keybinding(e.id))
        .collect();
    if entries.len() < MINIMUM_ENTRIES {
        let mut fillers: Vec<WatermarkEntry> = list(List::Filler, is_mac)
            .filter(|e| registered_with_keybinding(e.id))
            .collect();
        shuffle(&mut fillers, shuffle_seed);
        let missing = MINIMUM_ENTRIES - entries.len();
        entries.extend(fillers.into_iter().take(missing));
    }
    entries
}

/// The watermark: `.editor-group-watermark-wrapper`. `rows` are (label, keybinding);
/// `with_editors` is a group beside groups that have editors (narrower, shorter).
pub fn render_watermark(
    rows: Vec<(&'static str, String)>,
    with_editors: bool,
    description: Hsla,
    keybinding: KeybindingLabelStyle,
) -> Div {
    let count = rows.len();
    let list = div()
        .flex()
        .flex_col()
        .children(rows.into_iter().enumerate().map(|(i, (label, binding))| {
            div()
                .flex()
                .justify_between()
                .text_color(description)
                .mt(px(if i == 0 { 0. } else { ROW_MARGIN }))
                .mb(px(if i + 1 == count { 0. } else { ROW_MARGIN }))
                .child(div().child(label))
                .child(
                    div()
                        .ml(px(KEYBINDING_MARGIN_START))
                        .child(keybinding_label(&binding, keybinding)),
                )
        }));
    div()
        .debug_selector(|| "editor-group-watermark-wrapper".into())
        .relative()
        .size_full()
        .child(
            div()
                .debug_selector(|| "editor-group-watermark".into())
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .mx_auto()
                .my_auto()
                .max_w(px(if with_editors {
                    MAX_WIDTH_WITH_EDITORS
                } else {
                    MAX_WIDTH
                }))
                .h_full()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .w_full()
                        .gap(px(CONTAINER_GAP))
                        .child(
                            div()
                                .debug_selector(|| "watermark-letterpress".into())
                                .w_full()
                                .max_w(px(LETTERPRESS_MAX_WIDTH))
                                .max_h_full()
                                .aspect_square(),
                        )
                        .child(div().w_full().child(list)),
                ),
        )
}

/// Whether `App`'s keymap binds `id` (any `when`) and the command is registered.
pub fn registered_with_keybinding(id: &str, cx: &App) -> bool {
    cx.global::<crate::globals::Commands>().0.get(id).is_some()
        && cx
            .global::<crate::globals::KeymapGlobal>()
            .keymap
            .primary_binding_for(id, &nv_keymap::ContextKeys::new())
            .is_some()
}

/// The label of `id`'s primary keybinding as the palette shows it.
pub fn keybinding_of(id: &str, cx: &App) -> Option<String> {
    cx.global::<crate::globals::KeymapGlobal>()
        .keymap
        .primary_binding_for(id, &nv_keymap::ContextKeys::new())
        .map(|k| nv_keymap::mac_label(&k))
}

impl crate::workbench::Workbench {
    /// The watermark of an empty group, unless `workbench.tips.enabled` is off. Its labels are
    /// looked up in the keymap as the group draws (a handful of entries).
    pub fn watermark(&self, cx: &App) -> Option<Div> {
        use crate::globals::ThemeExt;
        if !self.settings.settings().workbench.tips_enabled {
            return None;
        }
        let entries = watermark_entries(
            self.folder.is_some(),
            cfg!(target_os = "macos"),
            &|id| registered_with_keybinding(id, cx),
            None,
        );
        let rows = entries
            .into_iter()
            .filter_map(|e| Some((e.label, keybinding_of(e.id, cx)?)))
            .collect();
        Some(render_watermark(
            rows,
            !self.documents.is_empty(),
            crate::theme_ext::color(cx.theme(), "descriptionForeground"),
            crate::quick_input::quick_pick_style(cx).keybinding,
        ))
    }
}
