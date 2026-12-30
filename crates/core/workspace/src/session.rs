//! What a window remembers between launches (the headless half of window state restore): its
//! folder, bounds, layout and editors, how `storage.json` keeps them, and the plan that turns
//! them into the windows to open at launch (`window.restoreWindows`).
//!
//! Everything read from disk is read leniently: a damaged value costs that value (a tab, a
//! window, the whole session) and never the rest of `storage.json`; a session of another
//! version is ignored, not misread.
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    fmt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

/// The version of the stored layout. A session of another version is not read.
pub const SESSION_VERSION: u32 = 1;

/// What is read of a session file is bounded: a hostile or runaway `storage.json` costs this
/// much work and no more.
pub const MAX_WINDOWS: usize = 32;
pub const MAX_GROUPS: usize = 16;
/// Tabs per group.
pub const MAX_TABS: usize = 512;
/// Tabs per window, over all its groups.
pub const MAX_WINDOW_TABS: usize = 1024;
/// Selections kept per file (written and read).
pub const MAX_SELECTIONS: usize = 100;
/// The longest `backupId` read.
const MAX_BACKUP_ID: usize = 64;

/// Points of a window that stay inside its display (the `validateWindowState` rule
/// `initial_bounds` ports).
const MIN_VISIBLE: f32 = 128.0;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SessionState {
    pub version: u32,
    pub windows: Vec<WindowSession>,
    pub last_active: Option<WindowSession>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WindowSession {
    pub folder: Option<PathBuf>,
    /// The normal (not maximized, not fullscreen) rectangle.
    pub bounds: Option<SavedBounds>,
    pub mode: WindowMode,
    pub layout: LayoutSession,
    /// Left to right (appearance order), with `share` summing to 1. Sessions written before
    /// `grid` existed restore their groups as columns from these shares.
    pub groups: Vec<GroupSession>,
    /// The editor grid's tree (`EditorGroups::get_layout`, the bundle's `getLayout`) of the
    /// groups in `groups` (a group with nothing to save is collapsed out of it); read only when
    /// its leaves match them.
    pub grid: Option<crate::grid::Layout>,
    pub active_group: usize,
    /// This window's zoom level (`window.zoomPerWindow`): absent, the configured one.
    pub zoom_level: Option<f64>,
    /// Stable per window; names its backup folder (hot exit).
    pub backup_id: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedBounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WindowMode {
    #[default]
    Normal,
    Maximized,
    Fullscreen,
}

/// The fields the workbench keeps today; sizes are `None` where it keeps none yet.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LayoutSession {
    pub sidebar_visible: bool,
    pub sidebar_view: String,
    pub sidebar_width: Option<f32>,
    pub panel_visible: bool,
    pub panel_view: String,
    pub panel_height: Option<f32>,
    pub panel_maximized: bool,
    /// The secondary side bar's width, and the width of a panel at the left or right: kept only
    /// once the user sized them (`SIDEBAR_SIZE`, `PANEL_SIZE`, `PANEL_LAST_NON_MAXIMIZED_*`).
    pub aux_width: Option<f32>,
    pub panel_width: Option<f32>,
    /// `PANEL_POSITION` (`left`, `right`, `bottom`, `top`).
    pub panel_position: Option<String>,
    /// Read from old files and ignored: `workbench.sideBar.location` decides the side.
    pub sidebar_position: Option<String>,
    /// `MAIN_EDITOR_CENTERED`.
    pub centered: Option<bool>,
    pub aux_visible: bool,
    /// Zen Mode's exit information while the window is in Zen Mode (`ZEN_MODE_EXIT_INFO`):
    /// a window reopened in Zen Mode still knows what leaving it must bring back.
    pub zen: Option<ZenSession>,
    /// What to bring back when the maximized secondary side bar is restored; `None` while it
    /// is not maximized (`AUXILIARYBAR_LAST_NON_MAXIMIZED_VISIBILITY`).
    pub aux_maximized: Option<AuxMaximized>,
}

/// The parts that showed before the secondary side bar was maximized.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AuxMaximized {
    pub sidebar_visible: bool,
    pub panel_visible: bool,
}

/// What entering Zen Mode changed (the bundle's `ZEN_MODE_EXIT_INFO`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ZenSession {
    pub transitioned_to_full_screen: bool,
    pub transitioned_to_centered_layout: bool,
    pub handle_notification_do_not_disturb: bool,
    pub was_visible_sidebar: bool,
    pub was_visible_panel: bool,
    pub was_visible_aux: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct GroupSession {
    pub tabs: Vec<TabSession>,
    pub active: Option<usize>,
    pub share: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum TabSession {
    File {
        path: PathBuf,
        #[serde(default)]
        preview: bool,
        #[serde(default)]
        sticky: bool,
        #[serde(default)]
        view: Option<ViewState>,
    },
    Untitled {
        number: u32,
        #[serde(default)]
        preview: bool,
    },
    /// "workspaceTrust", "settings", "keybindings", "welcome".
    Pane { pane: String },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ViewState {
    pub selections: Vec<SelectionPos>,
    /// The buffer line at the top of the view plus the fraction of its display row scrolled
    /// past (VS Code's `firstPosition` and `firstPositionDeltaTop`): a text position, so it
    /// means the same in a view that wraps or folds. Sessions written before the wrap work
    /// kept display rows, which are the same numbers when nothing wraps or folds.
    pub scroll_top: f32,
    /// The byte column in that line where the top display row starts (a wrapped line's
    /// continuation row); 0 for a line's first row.
    pub scroll_col: u32,
    pub scroll_left: f32,
    /// The collapsed regions as (start, end) buffer lines.
    pub folded: Vec<(u32, u32)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SelectionPos {
    pub anchor_line: u32,
    pub anchor_col: u32,
    pub head_line: u32,
    pub head_col: u32,
}

/// What [`new_backup_id`] makes: lower-case hex and dashes, so the id is safe as a folder name.
fn is_backup_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_BACKUP_ID
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b) || b == b'-')
}

/// A fresh id for a window's backup folder: unique across launches and across windows.
pub fn new_backup_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(
        "{nanos:x}-{:x}-{:x}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

// Lenient reading.

/// `object[name]` as a `T`; absent or of the wrong shape is `T::default()`.
fn field<T: DeserializeOwned + Default>(object: &serde_json::Map<String, Value>, name: &str) -> T {
    object
        .get(name)
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

fn finite(value: f32) -> bool {
    value.is_finite()
}

impl SessionState {
    /// Reads any JSON: whatever is not a session of this version is the empty session.
    pub fn from_value(value: &Value) -> SessionState {
        let Some(object) = value.as_object() else {
            return SessionState::default();
        };
        match object.get("version") {
            None => {}
            Some(v) if v.as_u64() == Some(0) || v.as_u64() == Some(SESSION_VERSION.into()) => {}
            Some(_) => return SessionState::default(),
        }
        let mut windows: Vec<WindowSession> = object
            .get("windows")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(WindowSession::from_value)
                    .take(MAX_WINDOWS)
                    .collect()
            })
            .unwrap_or_default();
        // Two windows with one id would share a backup folder and an entry.
        let mut seen: Vec<String> = Vec::new();
        for w in &mut windows {
            if seen.contains(&w.backup_id) {
                w.backup_id = new_backup_id();
            }
            seen.push(w.backup_id.clone());
        }
        let last_active = object.get("lastActive").and_then(WindowSession::from_value);
        SessionState {
            version: SESSION_VERSION,
            windows,
            last_active,
        }
    }

    /// Nothing to remember.
    pub fn is_empty(&self) -> bool {
        self.windows.is_empty() && self.last_active.is_none()
    }

    /// Drop windows whose folder is gone (an empty window's session stays) and tabs whose file
    /// is gone; fix `active`, `active_group` and `share`.
    pub fn prune(&mut self, exists: &dyn Fn(&Path) -> bool) {
        self.windows
            .retain(|w| w.folder.as_deref().is_none_or(exists));
        for w in &mut self.windows {
            w.prune(exists);
        }
        if self
            .last_active
            .as_ref()
            .is_some_and(|w| w.folder.as_deref().is_some_and(|f| !exists(f)))
        {
            self.last_active = None;
        }
        if let Some(w) = &mut self.last_active {
            w.prune(exists);
        }
    }

    /// A window closed. The last one to close becomes `last_active` (`window.restoreWindows`
    /// `one` reopens it); while others remain it only leaves the list.
    pub fn close_window(&mut self, closed: WindowSession, others_remain: bool) {
        self.windows.retain(|w| w.backup_id != closed.backup_id);
        if !others_remain {
            self.windows.clear();
            self.last_active = Some(closed);
        }
    }
}

impl WindowSession {
    /// `None` when `value` is not a window (not an object, or a folder that is not absolute).
    pub fn from_value(value: &Value) -> Option<WindowSession> {
        let object = value.as_object()?;
        let folder: Option<PathBuf> = match object.get("folder") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if Path::new(s).is_absolute() => Some(PathBuf::from(s)),
            Some(_) => return None,
        };
        let mut groups: Vec<GroupSession> = object
            .get("groups")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(GroupSession::from_value)
                    .take(MAX_GROUPS)
                    .collect()
            })
            .unwrap_or_default();
        cap_window_tabs(&mut groups);
        normalise_shares(&mut groups);
        let active_group: usize = field(object, "activeGroup");
        let bounds: Option<SavedBounds> = field(object, "bounds");
        let bounds = bounds.filter(|b| {
            [b.x, b.y, b.width, b.height].into_iter().all(finite) && b.width > 0. && b.height > 0.
        });
        let active_group = active_group.min(groups.len().saturating_sub(1));
        Some(WindowSession {
            folder,
            bounds,
            mode: field(object, "mode"),
            layout: object
                .get("layout")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default(),
            grid: object
                .get("grid")
                .and_then(|v| serde_json::from_value::<crate::grid::Layout>(v.clone()).ok())
                .filter(|g| crate::grid::leaf_count(g) == groups.len() && layout_is_sane(g)),
            groups,
            active_group,
            zoom_level: object
                .get("zoomLevel")
                .and_then(Value::as_f64)
                .filter(|l| (-8.0..=8.0).contains(l)),
            backup_id: object
                .get("backupId")
                .and_then(Value::as_str)
                .filter(|id| is_backup_id(id))
                .map_or_else(new_backup_id, str::to_string),
        })
    }

    fn prune(&mut self, exists: &dyn Fn(&Path) -> bool) {
        let kept = |g: &GroupSession| -> Vec<usize> {
            g.tabs
                .iter()
                .enumerate()
                .filter(|(_, t)| match t {
                    TabSession::File { path, .. } => exists(path),
                    _ => true,
                })
                .map(|(i, _)| i)
                .collect()
        };
        let keep_groups: Vec<usize> = self
            .groups
            .iter()
            .enumerate()
            .filter(|(_, g)| !kept(g).is_empty())
            .map(|(i, _)| i)
            .collect();
        let new_active_group = survivor(&keep_groups, self.active_group);
        let mut groups = Vec::new();
        for &i in &keep_groups {
            let g = &self.groups[i];
            let keep = kept(g);
            let active = g.active.and_then(|a| survivor(&keep, a));
            let tabs = keep.iter().map(|&t| g.tabs[t].clone()).collect();
            groups.push(GroupSession {
                tabs,
                active,
                share: g.share,
            });
        }
        normalise_shares(&mut groups);
        // A grid that described groups that are gone no longer matches the rest.
        if self
            .grid
            .as_ref()
            .is_some_and(|g| crate::grid::leaf_count(g) != groups.len())
        {
            self.grid = None;
        }
        self.groups = groups;
        self.active_group = new_active_group.unwrap_or(0);
    }
}

/// A saved grid with only finite, non-negative sizes and a bounded depth.
fn layout_is_sane(layout: &crate::grid::Layout) -> bool {
    fn sane(entries: &[crate::grid::LayoutGroup], depth: usize) -> bool {
        depth < 8
            && entries.iter().all(|e| {
                e.size.is_none_or(|s| s.is_finite() && s >= 0.)
                    && e.groups.as_deref().is_none_or(|g| sane(g, depth + 1))
            })
    }
    sane(&layout.groups, 0)
}

/// At most [`MAX_WINDOW_TABS`] tabs over all groups, the earlier groups first; a group the cap
/// would leave empty is dropped, and a kept group's active tab stays in range.
fn cap_window_tabs(groups: &mut Vec<GroupSession>) {
    let mut left = MAX_WINDOW_TABS;
    for g in groups.iter_mut() {
        g.tabs.truncate(left);
        left -= g.tabs.len();
        g.active = g.active.map(|a| a.min(g.tabs.len().saturating_sub(1)));
    }
    groups.retain(|g| !g.tabs.is_empty() || left > 0);
}

/// The position among `keep` (sorted original indices) of what was at `index`: itself if it
/// stays, else the next survivor, else the last one.
fn survivor(keep: &[usize], index: usize) -> Option<usize> {
    if keep.is_empty() {
        return None;
    }
    Some(
        keep.iter()
            .position(|&k| k >= index)
            .unwrap_or(keep.len() - 1),
    )
}

/// Shares that add up to 1; equal ones when they cannot be made to.
fn normalise_shares(groups: &mut [GroupSession]) {
    if groups.is_empty() {
        return;
    }
    for g in groups.iter_mut() {
        if !g.share.is_finite() || g.share < 0. {
            g.share = 0.;
        }
    }
    let total: f32 = groups.iter().map(|g| g.share).sum();
    // A sum that overflowed has no scale to divide by.
    if total <= f32::EPSILON || !total.is_finite() {
        let each = 1. / groups.len() as f32;
        groups.iter_mut().for_each(|g| g.share = each);
    } else {
        groups.iter_mut().for_each(|g| g.share /= total);
    }
}

impl GroupSession {
    fn from_value(value: &Value) -> Option<GroupSession> {
        let object = value.as_object()?;
        let tabs: Vec<TabSession> = object
            .get("tabs")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(TabSession::from_value)
                    .take(MAX_TABS)
                    .collect()
            })
            .unwrap_or_default();
        let active: Option<usize> = field(object, "active");
        let active = active
            .filter(|_| !tabs.is_empty())
            .map(|a| a.min(tabs.len() - 1));
        let share: f32 = field(object, "share");
        Some(GroupSession {
            tabs,
            active,
            share: if share.is_finite() { share } else { 0. },
        })
    }
}

impl TabSession {
    /// `None` for a tab of an unknown kind, of the wrong shape, or of a relative path.
    fn from_value(value: &Value) -> Option<TabSession> {
        let mut tab: TabSession = serde_json::from_value(value.clone()).ok()?;
        if let TabSession::File {
            view: Some(view), ..
        } = &mut tab
        {
            view.selections.truncate(MAX_SELECTIONS);
            view.folded.truncate(MAX_SELECTIONS * 10);
        }
        match &tab {
            TabSession::File { path, .. } if !path.is_absolute() => None,
            _ => Some(tab),
        }
    }
}

// The restore plan.

/// `window.restoreWindows`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreSetting {
    Preserve,
    All,
    Folders,
    One,
    None,
}

impl RestoreSetting {
    pub fn parse(text: &str) -> Option<RestoreSetting> {
        Some(match text {
            "preserve" => RestoreSetting::Preserve,
            "all" => RestoreSetting::All,
            "folders" => RestoreSetting::Folders,
            "one" => RestoreSetting::One,
            "none" => RestoreSetting::None,
            _ => return None,
        })
    }
}

/// `nv_settings::RestoreWindows` is the setting's one definition; this is its restore-plan name.
impl From<nv_settings::RestoreWindows> for RestoreSetting {
    fn from(setting: nv_settings::RestoreWindows) -> Self {
        use nv_settings::RestoreWindows as R;
        match setting {
            R::Preserve => RestoreSetting::Preserve,
            R::All => RestoreSetting::All,
            R::Folders => RestoreSetting::Folders,
            R::One => RestoreSetting::One,
            R::None => RestoreSetting::None,
        }
    }
}

impl fmt::Display for RestoreSetting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            RestoreSetting::Preserve => "preserve",
            RestoreSetting::All => "all",
            RestoreSetting::Folders => "folders",
            RestoreSetting::One => "one",
            RestoreSetting::None => "none",
        })
    }
}

/// What the command line asked for, already classified.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launch {
    pub folders: Vec<PathBuf>,
    pub files: Vec<PathBuf>,
}

impl Launch {
    /// The paths of a command line run in `cwd`: a directory is a folder (by its real path),
    /// anything else a file (a missing one is a new file, which the first save creates).
    pub fn classify(
        args: &[std::ffi::OsString],
        cwd: &Path,
        is_dir: &dyn Fn(&Path) -> bool,
    ) -> Launch {
        let mut launch = Launch::default();
        for arg in args {
            let path = cwd.join(arg);
            let path = std::path::absolute(&path).unwrap_or(path);
            if is_dir(&path) {
                launch.folders.push(path.canonicalize().unwrap_or(path));
            } else {
                launch.files.push(path);
            }
        }
        launch
    }
}

/// One window to open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WindowPlan {
    pub session: Option<WindowSession>,
    pub open_folder: Option<PathBuf>,
    pub open_files: Vec<PathBuf>,
    pub restore_editors: bool,
}

/// A folder under the system temp directory is transient: its editors are not restored.
fn is_transient(path: &Path) -> bool {
    let temp = std::env::temp_dir();
    path.starts_with(&temp) || temp.canonicalize().is_ok_and(|real| path.starts_with(real))
}

fn plan_for(
    session: &WindowSession,
    restore_editors_setting: bool,
    files: Vec<PathBuf>,
    keep_editors: bool,
) -> WindowPlan {
    WindowPlan {
        open_folder: session.folder.clone(),
        session: Some(session.clone()),
        open_files: files,
        restore_editors: keep_editors
            && restore_editors_setting
            && !session.folder.as_deref().is_some_and(is_transient),
    }
}

fn empty_plan(files: Vec<PathBuf>) -> WindowPlan {
    WindowPlan {
        open_files: files,
        ..WindowPlan::default()
    }
}

/// Which windows open at launch. `exists` is the filesystem probe (injected, so tests need no
/// disk).
pub fn plan_restore(
    setting: RestoreSetting,
    session: &SessionState,
    launch: &Launch,
    restore_editors_setting: bool,
    exists: &dyn Fn(&Path) -> bool,
) -> Vec<WindowPlan> {
    let mut saved = session.clone();
    saved.prune(exists);
    let preserve = setting == RestoreSetting::Preserve;

    // A folder on the command line, without `preserve`: that folder only, with its saved
    // editors when it was open before.
    if let Some(folder) = launch.folders.first().filter(|_| !preserve) {
        let before = saved
            .windows
            .iter()
            .chain(saved.last_active.as_ref())
            .find(|w| w.folder.as_ref() == Some(folder))
            .cloned();
        let keep = launch.files.is_empty();
        let mut plan = match &before {
            Some(w) => plan_for(w, restore_editors_setting, launch.files.clone(), keep),
            None => empty_plan(launch.files.clone()),
        };
        plan.open_folder = Some(folder.clone());
        return vec![plan];
    }

    // The windows that were open; with none listed (the last one was closed and the app quit)
    // the one closed last (VS Code reopens `lastActiveWindow`).
    let open: Vec<&WindowSession> = if saved.windows.is_empty() {
        saved.last_active.iter().collect()
    } else {
        saved.windows.iter().collect()
    };
    let selected: Vec<&WindowSession> = match setting {
        RestoreSetting::All | RestoreSetting::Preserve => open,
        RestoreSetting::Folders => open.into_iter().filter(|w| w.folder.is_some()).collect(),
        RestoreSetting::One => saved
            .last_active
            .as_ref()
            .or(saved.windows.first())
            .into_iter()
            .collect(),
        RestoreSetting::None => Vec::new(),
    };
    let last_active = saved
        .last_active
        .as_ref()
        .and_then(|l| selected.iter().position(|w| w.backup_id == l.backup_id))
        .or(selected.len().checked_sub(1));
    // Launch files go to the last active window: `preserve` keeps its editors, the others
    // replace them.
    let mut plans: Vec<WindowPlan> = selected
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let gets_files = Some(i) == last_active && !launch.files.is_empty();
            let files = if gets_files {
                launch.files.clone()
            } else {
                Vec::new()
            };
            plan_for(w, restore_editors_setting, files, !gets_files || preserve)
        })
        .collect();
    if preserve {
        for folder in &launch.folders {
            if !plans.iter().any(|p| p.open_folder.as_ref() == Some(folder)) {
                plans.push(WindowPlan {
                    open_folder: Some(folder.clone()),
                    ..WindowPlan::default()
                });
            }
        }
        if plans.iter().all(|p| p.open_files.is_empty()) && !launch.files.is_empty() {
            // No restored window took the files: the last window opened does.
            if let Some(last) = plans.last_mut() {
                last.open_files = launch.files.clone();
            }
        }
    }
    if plans.is_empty() {
        plans.push(empty_plan(launch.files.clone()));
    }
    plans
}

// Bounds.

/// A rectangle in points: a display's work area, or a window.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

fn distance_to(rect: &Rect, x: f32, y: f32) -> f32 {
    let dx = (rect.x - x).max(0.).max(x - (rect.x + rect.w));
    let dy = (rect.y - y).max(0.).max(y - (rect.y + rect.h));
    dx.hypot(dy)
}

/// A saved window rectangle back onto a connected display: the one holding its centre, else
/// the nearest (the primary on a tie); then fitted into it as `validateWindowState` does (no
/// larger than the display, inside it, and at least 128 points of it showing). With no display
/// at all, as saved.
pub fn restore_bounds(saved: SavedBounds, displays: &[Rect], primary: usize) -> Rect {
    let window = Rect {
        x: saved.x,
        y: saved.y,
        w: saved.width,
        h: saved.height,
    };
    if displays.is_empty() {
        return window;
    }
    let (cx, cy) = (window.x + window.w / 2., window.y + window.h / 2.);
    let primary = primary.min(displays.len() - 1);
    let holder = displays
        .iter()
        .position(|d| distance_to(d, cx, cy) == 0.)
        .unwrap_or_else(|| {
            let mut best = primary;
            for (i, d) in displays.iter().enumerate() {
                if distance_to(d, cx, cy) < distance_to(&displays[best], cx, cy) {
                    best = i;
                }
            }
            best
        });
    let d = displays[holder];
    let mut r = window;
    r.x = r.x.max(d.x);
    r.y = r.y.max(d.y);
    r.w = r.w.min(d.w);
    r.h = r.h.min(d.h);
    if r.x > d.x + d.w - MIN_VISIBLE {
        r.x = d.x + d.w - r.w;
    }
    if r.y > d.y + d.h - MIN_VISIBLE {
        r.y = d.y + d.h - r.h;
    }
    r.x = r.x.max(d.x);
    r.y = r.y.max(d.y);
    r
}
