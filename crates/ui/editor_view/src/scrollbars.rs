//! When the editor's scrollbars show, ported from VS Code's `AbstractScrollableElement` and
//! `ScrollbarVisibilityController` (`editor.scrollbar.vertical/horizontal` "auto"):
//!
//! ```text
//! _onDragStart(){this._isDragging=!0,this._reveal()}_onDragEnd(){this._isDragging=!1,this._hide()}
//! _onMouseLeave(e){this._mouseIsOver=!1,this._hide()}_onMouseOver(e){this._mouseIsOver=!0,this._reveal()}
//! _reveal(){this._verticalScrollbar.beginReveal(),this._horizontalScrollbar.beginReveal(),this._scheduleHide()}
//! _hide(){!this._mouseIsOver&&!this._isDragging&&(this._verticalScrollbar.beginHide(),this._horizontalScrollbar.beginHide())}
//! _scheduleHide(){!this._mouseIsOver&&!this._isDragging&&this._hideTimeout.cancelAndSet(()=>this._hide(),pVn)}
//! _onDidScroll(e){…this._revealOnScroll&&this._reveal()…}                        // pVn=500
//! ensureVisibility(){if(!this._isNeeded){this._hide(!1);return}this._shouldBeVisible?this._reveal():this._hide(!0)}
//! _reveal(){this._isVisible||(this._isVisible=!0,this._revealTimer.setIfNotSet(()=>{…setClassName(this._visibleClassName)},0))}
//! _hide(o){this._revealTimer.cancel(),this._isVisible&&(this._isVisible=!1,…setClassName(this._invisibleClassName+(o?" fade":"")))}
//! ```
//!
//! and the CSS that animates the classes: `.monaco-scrollable-element>.visible{opacity:1;…
//! transition:opacity .1s linear}`, `….invisible{opacity:0;pointer-events:none}`,
//! `….invisible.fade{transition:opacity .8s linear}`. The 0ms reveal timer is folded into the
//! reveal: a hide in the same turn cancels it, which leaves the opacity where it was either way.
use std::time::{Duration, Instant};

/// `_scheduleHide`'s timeout (`pVn=500`).
pub const HIDE_DELAY: Duration = Duration::from_millis(500);
/// `.visible{transition:opacity .1s linear}`.
pub const REVEAL: Duration = Duration::from_millis(100);
/// `.invisible.fade{transition:opacity .8s linear}`.
pub const FADE_OUT: Duration = Duration::from_millis(800);

/// A linear CSS transition of the scrollbar's opacity, with the CSS Transitions bookkeeping
/// for reversals ("reversing-adjusted start value" and "reversing shortening factor").
#[derive(Clone, Copy, Debug)]
struct Opacity {
    from: f32,
    to: f32,
    start: Option<Instant>,
    duration: Duration,
    reversing_start: f32,
    shortening: f64,
}

impl Opacity {
    fn at(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            start: None,
            duration: Duration::ZERO,
            reversing_start: value,
            shortening: 1.0,
        }
    }

    fn progress(&self, now: Instant) -> f64 {
        match self.start {
            Some(start) if !self.duration.is_zero() => {
                let elapsed = now.saturating_duration_since(start).as_nanos() as f64;
                (elapsed / self.duration.as_nanos() as f64).min(1.0)
            }
            _ => 1.0,
        }
    }

    fn value(&self, now: Instant) -> f32 {
        let p = self.progress(now) as f32;
        self.from + (self.to - self.from) * p
    }

    fn running(&self, now: Instant) -> bool {
        self.progress(now) < 1.0
    }

    /// The style changed to `to` with a `duration` transition (zero: `transition:none`).
    fn transition(&mut self, to: f32, duration: Duration, now: Instant) {
        let current = self.value(now);
        if duration.is_zero() || current == to {
            *self = Self::at(to);
            return;
        }
        *self = if self.running(now) && self.reversing_start == to {
            let factor =
                (self.progress(now) * self.shortening + (1.0 - self.shortening)).clamp(0.0, 1.0);
            Self {
                from: current,
                to,
                start: Some(now),
                duration: duration.mul_f64(factor),
                reversing_start: self.to,
                shortening: factor,
            }
        } else {
            Self {
                from: current,
                to,
                start: Some(now),
                duration,
                reversing_start: current,
                shortening: 1.0,
            }
        };
    }
}

/// One scrollbar's `ScrollbarVisibilityController`.
#[derive(Clone, Copy, Debug)]
pub struct Scrollbar {
    needed: bool,
    should_be_visible: bool,
    visible: bool,
    opacity: Opacity,
}

impl Default for Scrollbar {
    fn default() -> Self {
        Self {
            needed: false,
            should_be_visible: false,
            visible: false,
            opacity: Opacity::at(0.0),
        }
    }
}

impl Scrollbar {
    /// Has the `visible` class: it takes the pointer (`.invisible` has `pointer-events:none`).
    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Its opacity at `now`, 0 to 1.
    pub fn opacity(&self, now: Instant) -> f32 {
        self.opacity.value(now)
    }

    fn animating(&self, now: Instant) -> bool {
        self.opacity.running(now)
    }

    fn set_needed(&mut self, needed: bool, now: Instant) {
        if self.needed != needed {
            self.needed = needed;
            self.ensure_visibility(now);
        }
    }

    fn set_should_be_visible(&mut self, visible: bool, now: Instant) {
        if self.should_be_visible != visible {
            self.should_be_visible = visible;
            self.ensure_visibility(now);
        }
    }

    fn ensure_visibility(&mut self, now: Instant) {
        if !self.needed {
            self.hide(false, now);
        } else if self.should_be_visible {
            self.reveal(now);
        } else {
            self.hide(true, now);
        }
    }

    fn reveal(&mut self, now: Instant) {
        if !self.visible {
            self.visible = true;
            self.opacity.transition(1.0, REVEAL, now);
        }
    }

    fn hide(&mut self, fade: bool, now: Instant) {
        if self.visible {
            self.visible = false;
            let duration = if fade { FADE_OUT } else { Duration::ZERO };
            self.opacity.transition(0.0, duration, now);
        }
    }
}

/// The editor's two scrollbars and what reveals them: the pointer over the editor, a
/// slider drag, and any scroll (position or size), which shows them for [`HIDE_DELAY`].
#[derive(Clone, Copy, Debug, Default)]
pub struct ScrollbarVisibility {
    vertical: Scrollbar,
    horizontal: Scrollbar,
    mouse_over: bool,
    dragging: bool,
    hide_at: Option<Instant>,
}

impl ScrollbarVisibility {
    pub fn vertical(&self) -> &Scrollbar {
        &self.vertical
    }

    pub fn horizontal(&self) -> &Scrollbar {
        &self.horizontal
    }

    /// Whether each scrollbar has something to scroll (`ScrollbarState.isNeeded`).
    pub fn set_needed(&mut self, vertical: bool, horizontal: bool, now: Instant) {
        self.vertical.set_needed(vertical, now);
        self.horizontal.set_needed(horizontal, now);
    }

    pub fn mouse_over(&mut self, now: Instant) {
        self.mouse_over = true;
        self.reveal(now);
    }

    pub fn mouse_leave(&mut self, now: Instant) {
        self.mouse_over = false;
        self.hide(now);
    }

    pub fn is_mouse_over(&self) -> bool {
        self.mouse_over
    }

    /// The scroll position or the scroll dimensions changed (`_onDidScroll`).
    pub fn scrolled(&mut self, now: Instant) {
        self.reveal(now);
    }

    pub fn drag_start(&mut self, now: Instant) {
        self.dragging = true;
        self.reveal(now);
    }

    pub fn drag_end(&mut self, now: Instant) {
        self.dragging = false;
        self.hide(now);
    }

    /// When the pending hide runs, if one is scheduled.
    pub fn hide_deadline(&self) -> Option<Instant> {
        self.hide_at
    }

    /// Run the hide scheduled for [`Self::hide_deadline`] once `now` has reached it.
    pub fn fire_hide_timer(&mut self, now: Instant) {
        if self.hide_at.is_some_and(|at| now >= at) {
            self.hide_at = None;
            self.hide(now);
        }
    }

    /// An opacity transition is still running: paint again next frame.
    pub fn animating(&self, now: Instant) -> bool {
        self.vertical.animating(now) || self.horizontal.animating(now)
    }

    fn reveal(&mut self, now: Instant) {
        self.vertical.set_should_be_visible(true, now);
        self.horizontal.set_should_be_visible(true, now);
        if !self.mouse_over && !self.dragging {
            self.hide_at = Some(now + HIDE_DELAY);
        }
    }

    fn hide(&mut self, now: Instant) {
        if !self.mouse_over && !self.dragging {
            self.vertical.set_should_be_visible(false, now);
            self.horizontal.set_should_be_visible(false, now);
        }
    }
}

/// How a slider is painted: `.slider` (`scrollbarSlider.background`), `.slider:hover`
/// (`.hoverBackground`) and `.slider.active` while dragged (`.activeBackground`, later in the
/// CSS, so it wins over hover).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SliderState {
    #[default]
    Normal,
    Hovered,
    Active,
}

impl SliderState {
    pub fn new(hovered: bool, dragged: bool) -> Self {
        match (hovered, dragged) {
            (_, true) => Self::Active,
            (true, false) => Self::Hovered,
            (false, false) => Self::Normal,
        }
    }
}
