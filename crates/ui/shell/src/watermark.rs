//! The empty-editor watermark (VS Code's `EditorGroupWatermark`): in a group with no editor, a
//! few commands with their keybindings. The entry tables come from the bundle
//! (`data/watermark.tsv`, written by `scripts/gen_watermark.py`), and the metrics are those of
//! its CSS (`tests/fixtures/watermark-css.txt` holds the rules they are asserted against).
//! The letterpress logo is not shipped: its box is drawn, empty.
use gpui::{
    AnyElement, App, Bounds, Div, Element, ElementId, Global, GlobalElementId, Hsla,
    InspectorElementId, InteractiveElement, IntoElement, LayoutId, ParentElement, Pixels, Style,
    Styled, Window, div, px, relative,
};
use nv_palette::{KeybindingLabelStyle, keybinding_label};
use std::{rc::Rc, sync::OnceLock};

/// `EditorGroupWatermark.MINIMUM_ENTRIES`.
pub const MINIMUM_ENTRIES: usize = 3;
/// `.editor-group-watermark{max-width:272px}`, and 200px when other groups have editors (the
/// shortcuts are hidden then, so that variant is never drawn; the values stay for the CSS
/// check).
pub const MAX_WIDTH: f32 = 272.;
pub const MAX_WIDTH_WITH_EDITORS: f32 = 200.;
/// `.editor-group-watermark{height:calc(100% - 70px)}` when other groups have editors.
pub const HEIGHT_REDUCTION_WITH_EDITORS: f32 = 70.;
/// `.editor-group-container.max-height-478px .editor-group-watermark .shortcuts{display:none}`:
/// a group this tall or shorter shows no shortcuts (`EditorGroupView.layout`).
pub const MAX_HEIGHT_WITHOUT_SHORTCUTS: f32 = 478.;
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
    /// The entry's native `when` clause (empty: none).
    pub when: &'static str,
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
                        when: f.get(4).copied().unwrap_or(""),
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

/// The watermark: `.editor-group-watermark-wrapper`. `rows` are (label, keybinding).
pub fn render_watermark(
    rows: &[(&'static str, String)],
    description: Hsla,
    keybinding: KeybindingLabelStyle,
) -> Div {
    let count = rows.len();
    let list = div()
        .flex()
        .flex_col()
        .children(rows.iter().enumerate().map(|(i, (label, binding))| {
            div()
                .flex()
                .justify_between()
                .text_color(description)
                .mt(px(if i == 0 { 0. } else { ROW_MARGIN }))
                .mb(px(if i + 1 == count { 0. } else { ROW_MARGIN }))
                .child(div().child(*label))
                .child(
                    div()
                        .ml(px(KEYBINDING_MARGIN_START))
                        .child(keybinding_label(binding, keybinding)),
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
                .max_w(px(MAX_WIDTH))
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

/// Whether the entry's `when` holds in the (empty) context. A clause that does not parse
/// holds.
pub fn when_holds(id: &str) -> bool {
    table()
        .iter()
        .find(|r| r.entry.id == id && !r.entry.when.is_empty())
        .is_none_or(|r| {
            nv_keymap::WhenExpr::parse(r.entry.when)
                .map_or(true, |e| e.eval(&nv_keymap::ContextKeys::new()))
        })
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

/// Bumped whenever the keymap changes, so the watermark's labels are looked up again.
#[derive(Default)]
pub struct KeymapRevision(pub u64);
impl Global for KeymapRevision {}

pub fn keymap_revision(cx: &App) -> u64 {
    cx.try_global::<KeymapRevision>().map_or(0, |r| r.0)
}

pub fn bump_keymap_revision(cx: &mut App) {
    cx.default_global::<KeymapRevision>().0 += 1;
}

/// The rows of the watermark and what they were computed for: the entries are filtered, the
/// filler rows shuffled and the keybinding labels looked up once, until the keymap or the
/// folder changes (the bundle shuffles once per `render()` and refreshes its labels on
/// `onDidUpdateKeybindings`).
pub struct WatermarkCache {
    has_folder: bool,
    revision: u64,
    rows: Rc<Vec<(&'static str, String)>>,
}

/// Lays its child out only when the space it is given is taller than `min`: the
/// `.max-height-478px` rule, which has no container query in gpui.
struct TallerThan {
    min: f32,
    child: Option<AnyElement>,
}

impl IntoElement for TallerThan {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for TallerThan {
    type RequestLayoutState = ();
    type PrepaintState = bool;

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let tall = f32::from(bounds.size.height) > self.min;
        if tall && let Some(child) = &mut self.child {
            child.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
        }
        tall
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        tall: &mut bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        if *tall && let Some(child) = &mut self.child {
            child.paint(window, cx);
        }
    }
}

impl crate::workbench::Workbench {
    /// The rows to list (see [`WatermarkCache`]); computed again only when the folder or the
    /// keymap changed.
    pub fn watermark_rows(&self, cx: &App) -> Rc<Vec<(&'static str, String)>> {
        let has_folder = self.folder.is_some();
        let revision = keymap_revision(cx);
        let mut cache = self.watermark_cache.borrow_mut();
        if let Some(c) = cache.as_ref()
            && c.has_folder == has_folder
            && c.revision == revision
        {
            return c.rows.clone();
        }
        let entries = watermark_entries(
            has_folder,
            cfg!(target_os = "macos"),
            &|id| registered_with_keybinding(id, cx) && when_holds(id),
            None,
        );
        let rows = Rc::new(
            entries
                .into_iter()
                .filter_map(|e| Some((e.label, keybinding_of(e.id, cx)?)))
                .collect::<Vec<_>>(),
        );
        *cache = Some(WatermarkCache {
            has_folder,
            revision,
            rows: rows.clone(),
        });
        rows
    }

    /// The watermark of an empty group, unless `workbench.tips.enabled` is off. VS Code hides its
    /// shortcuts (and the logo has no box without them) when the editor area has more than one
    /// group (`.content:not(.empty)`) and in a group 478px tall or less.
    pub fn watermark(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        use crate::globals::ThemeExt;
        if !self.settings.settings().workbench.tips_enabled || self.groups.groups().len() != 1 {
            return None;
        }
        let rows = self.watermark_rows(cx);
        let content = render_watermark(
            &rows,
            crate::theme_ext::color(cx.theme(), "descriptionForeground"),
            crate::quick_input::quick_pick_style(cx).keybinding,
        );
        Some(TallerThan {
            min: MAX_HEIGHT_WITHOUT_SHORTCUTS,
            child: Some(content.into_any_element()),
        })
    }
}
