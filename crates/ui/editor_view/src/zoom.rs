//! Editor font zoom: VS Code's `EditorZoom` (`wR`) and the zoom half of `FontInfo._create`,
//! plus the `editor.mouseWheelZoom` gesture of `_setupMouseWheelZoomListener`.

use gpui::WindowId;
use std::collections::HashMap;

/// `EditorZoom.setZoomLevel` clamps to this range.
pub const MIN_ZOOM: f64 = -5.0;
pub const MAX_ZOOM: f64 = 20.0;

/// The window's editor zoom, a gpui global: one level shared by every editor, never saved.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EditorZoom(pub f64);

impl EditorZoom {
    pub fn level(&self) -> f64 {
        self.0
    }

    /// Clamps to [`MIN_ZOOM`, `MAX_ZOOM`]; true when the level changed. A fractional level is
    /// kept.
    pub fn set(&mut self, level: f64) -> bool {
        let level = if level.is_nan() {
            self.0
        } else {
            level.clamp(MIN_ZOOM, MAX_ZOOM)
        };
        let changed = level != self.0;
        self.0 = level;
        changed
    }
}

impl gpui::Global for EditorZoom {}

/// `NWt.setZoomLevel` ignores a level outside this range.
pub const MIN_WINDOW_ZOOM: f64 = -8.0;
pub const MAX_WINDOW_ZOOM: f64 = 8.0;

/// The window zoom (`window.zoomLevel`) of each window, a gpui global apart from the editor
/// font zoom. A window without an entry is at level 0. The scale is `1.2^level` (`ZoomFactor`).
#[derive(Clone, Debug)]
pub struct WindowZoom {
    levels: HashMap<WindowId, f64>,
    /// `window.zoomPerWindow`: a step applies to one window (the default) or to all.
    per_window: bool,
    /// `window.zoomLevel`: where a window starts and reset returns to.
    configured: f64,
}

impl Default for WindowZoom {
    fn default() -> Self {
        Self {
            levels: HashMap::new(),
            per_window: true,
            configured: 0.0,
        }
    }
}

impl WindowZoom {
    pub fn per_window(&self) -> bool {
        self.per_window
    }

    pub fn configured(&self) -> f64 {
        self.configured
    }

    /// The settings the commands read; true when they changed.
    pub fn set_config(&mut self, per_window: bool, configured: f64) -> bool {
        let changed = self.per_window != per_window || self.configured != configured;
        self.per_window = per_window;
        self.configured = configured;
        changed
    }

    pub fn level(&self, window: WindowId) -> f64 {
        self.levels.get(&window).copied().unwrap_or(0.0)
    }

    pub fn factor(&self, window: WindowId) -> f32 {
        1.2f64.powf(self.level(window)) as f32
    }

    /// Whether `window` has a level of its own yet.
    pub fn has(&self, window: WindowId) -> bool {
        self.levels.contains_key(&window)
    }

    /// Sets one window's level; true when it changed. A level outside the range (or not a
    /// number) is ignored, as the bundle ignores it.
    pub fn set(&mut self, window: WindowId, level: f64) -> bool {
        if !(MIN_WINDOW_ZOOM..=MAX_WINDOW_ZOOM).contains(&level) {
            return false;
        }
        self.levels.insert(window, level) != Some(level)
    }

    /// Sets every window that has a level; true when one changed.
    pub fn set_all(&mut self, level: f64) -> bool {
        if !(MIN_WINDOW_ZOOM..=MAX_WINDOW_ZOOM).contains(&level) {
            return false;
        }
        let mut changed = false;
        for l in self.levels.values_mut() {
            changed |= *l != level;
            *l = level;
        }
        changed
    }
}

impl gpui::Global for WindowZoom {}

/// `FontInfo._create` with zoom: `u = 1 + level / 10` scales the font size (not rounded) and
/// the line height (truncated).
pub fn zoomed(font_size: f32, line_height: f32, level: f64) -> (f32, f32) {
    if level == 0.0 {
        return (font_size, line_height);
    }
    let u = 1.0 + level * 0.1;
    (
        (font_size as f64 * u) as f32,
        (line_height as f64 * u).trunc() as f32,
    )
}

/// The wheel modifier on macOS: `(metaKey || ctrlKey) && !shiftKey && !altKey`.
pub fn wheel_modifier(cmd: bool, ctrl: bool, shift: bool, alt: bool) -> bool {
    (cmd || ctrl) && !shift && !alt
}

/// A pause longer than this starts a new trackpad gesture.
const GESTURE_GAP_MS: u64 = 50;

/// Pixels per wheel tick (`StandardWheelEvent`: `-deltaY / 40` in pixel mode).
pub const PIXELS_PER_TICK: f32 = 40.0;

/// One trackpad gesture of `_setupMouseWheelZoomListener`.
#[derive(Debug, Default)]
pub struct WheelZoom {
    last_ms: Option<u64>,
    start_level: f64,
    latched: bool,
    accumulated: f64,
}

impl WheelZoom {
    /// `delta_y` (in wheel ticks) is positive when scrolling up. Returns the level to set, or `None` when the
    /// event is not a zoom.
    pub fn on_wheel(
        &mut self,
        now_ms: u64,
        delta_y: f32,
        physical: bool,
        modifier: bool,
        level: f64,
    ) -> Option<f64> {
        if physical {
            return modifier.then(|| level + if delta_y > 0.0 { 1.0 } else { -1.0 });
        }
        let new_gesture = self
            .last_ms
            .is_none_or(|last| now_ms.saturating_sub(last) > GESTURE_GAP_MS);
        if new_gesture {
            self.start_level = level;
            self.latched = modifier;
            self.accumulated = 0.0;
        }
        self.last_ms = Some(now_ms);
        self.accumulated += delta_y as f64;
        self.latched
            .then(|| self.start_level + self.accumulated / 5.0)
    }
}
