//! A context menu in VS Code's custom (DOM) menu look: a rounded panel of items with a
//! keybinding column, separators and submenus, driven by the keyboard and the pointer.
//!
//! The geometry is VS Code's `Menu` style sheet (`dZi` in `workbench.desktop.main.js`, which
//! `menu.ts` injects) and its context view layout (`D0e`/`nIe`); each constant below names the
//! rule it comes from. The widget knows no theme and no commands: the host gives it [`Entry`]
//! values with the keybinding label already looked up, and a [`MenuStyle`] of resolved
//! colours, and hears back [`ContextMenuEvent`]s.
//!
//! [`Nav`] and the layout functions are pure; [`ContextMenu`] is the gpui view.
use gpui::{
    App, BoxShadow, Context, EventEmitter, FocusHandle, Focusable, Hsla, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, Render, SharedString, Window, div,
    hsla, point, prelude::*, px,
};
use std::time::Duration;

/// `.monaco-menu{font-size:13px}`; labels, keybindings inherit it
/// (`.action-label:not(.separator),.keybinding{font-size:inherit}`).
pub const FONT_SIZE: f32 = 13.;
/// `.action-menu-item{height:24px}`.
pub const ITEM_HEIGHT: f32 = 24.;
/// `.codicon{font-size:16px}` of the check.
const CHECK_SIZE: f32 = 16.;
/// `.action-menu-item{margin:0 4px}`.
pub const ITEM_MARGIN: f32 = 4.;
/// `.action-menu-item{border-radius:var(--vscode-cornerRadius-medium)}`: 6.
pub const ITEM_RADIUS: f32 = 6.;
/// `.action-label:not(.separator),.keybinding{padding:0 2em}`: 2 × 13px.
pub const TEXT_PADDING: f32 = 26.;
/// `.action-label.separator{border-bottom:1px solid;margin:5px 0!important;height:0!important}`.
pub const SEPARATOR_HEIGHT: f32 = 11.;
pub const SEPARATOR_MARGIN: f32 = 5.;
/// `.monaco-action-bar.vertical{padding:4px 0}`.
pub const PADDING_Y: f32 = 4.;
/// `.monaco-menu{border:var(--vscode-strokeThickness) solid var(--vscode-menu-border)}`.
pub const BORDER: f32 = 1.;
/// `.monaco-menu{min-width:160px}`.
pub const MIN_WIDTH: f32 = 160.;
/// `.monaco-menu{border-radius:var(--vscode-cornerRadius-large)}`: 8.
pub const RADIUS: f32 = 8.;
/// `.submenu-indicator.codicon{font-size:16px!important}`.
pub const CHEVRON_SIZE: f32 = 16.;
/// `.submenu-indicator{padding:0 1.8em}` at 16px (28.8 each side) around a `::before` whose
/// `margin-right:-20px` takes 20px of the right padding: the indicator is 53.6 wide and the
/// glyph ends 8.8 from the item's right edge.
pub const SUBMENU_INDICATOR_WIDTH: f32 = 53.6;
pub const CHEVRON_RIGHT: f32 = 8.8;
/// `.keybinding,.submenu-indicator{opacity:.7}`, unset while the item is focused.
pub const DIM_OPACITY: f32 = 0.7;
/// `.action-item.disabled .keybinding{opacity:.4}`.
pub const DISABLED_OPACITY: f32 = 0.4;
/// `r.style.maxHeight = max(10, innerHeight - top - 35)`.
pub const MAX_HEIGHT_MARGIN: f32 = 35.;
/// `calculateSubmenuMenuLayout`: a submenu that would cover its item moves 10px in.
pub const SUBMENU_OVERLAP: f32 = 10.;
/// `showScheduler`: a submenu opens 250ms after the pointer settles on its item.
pub const SUBMENU_OPEN_DELAY: Duration = Duration::from_millis(250);
/// `hideScheduler`: a submenu closes 750ms after its item loses the focus.
pub const SUBMENU_CLOSE_DELAY: Duration = Duration::from_millis(750);
/// `runOnceToEnableMouseUp`: an item takes mouse-up clicks 100ms after it renders, so the
/// release of the click that opened the menu does not run an item.
pub const MOUSE_UP_ARM_DELAY: Duration = Duration::from_millis(100);

/// One command of a menu.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// What the host gets back in [`ContextMenuEvent::Activate`].
    pub id: SharedString,
    pub label: SharedString,
    /// The keybinding's label as VS Code prints it (`⌘X`).
    pub keybinding: Option<SharedString>,
    /// A disabled item is shown dimmed and skipped by the keyboard.
    pub enabled: bool,
    /// A check at the item's left edge (`toggled`, `Action.checked`).
    pub checked: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Submenu {
    pub label: SharedString,
    pub entries: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Item(Item),
    Separator,
    Submenu(Submenu),
}

impl Entry {
    pub fn item(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Entry {
        Entry::Item(Item {
            id: id.into(),
            label: label.into(),
            keybinding: None,
            enabled: true,
            checked: false,
        })
    }

    pub fn checked(mut self, checked: bool) -> Entry {
        if let Entry::Item(item) = &mut self {
            item.checked = checked;
        }
        self
    }

    pub fn with_keybinding(mut self, keybinding: impl Into<SharedString>) -> Entry {
        if let Entry::Item(item) = &mut self {
            item.keybinding = Some(keybinding.into());
        }
        self
    }

    pub fn disabled(mut self) -> Entry {
        if let Entry::Item(item) = &mut self {
            item.enabled = false;
        }
        self
    }

    pub fn submenu(label: impl Into<SharedString>, entries: Vec<Entry>) -> Entry {
        Entry::Submenu(Submenu {
            label: label.into(),
            entries,
        })
    }

    /// The keyboard and pointer can land on it.
    fn focusable(&self) -> bool {
        match self {
            Entry::Item(i) => i.enabled,
            Entry::Submenu(_) => true,
            Entry::Separator => false,
        }
    }

    fn height(&self) -> f32 {
        match self {
            Entry::Separator => SEPARATOR_HEIGHT,
            _ => ITEM_HEIGHT,
        }
    }
}

/// Drops what `Menu`'s constructor drops: separators first, last or doubled, and (as the menu
/// service does) submenus with nothing in them. Applies to every submenu.
pub fn normalize(entries: Vec<Entry>) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::with_capacity(entries.len());
    for entry in entries {
        match entry {
            Entry::Separator => {
                if !out.is_empty() && !matches!(out.last(), Some(Entry::Separator)) {
                    out.push(Entry::Separator);
                }
            }
            Entry::Submenu(s) => {
                let entries = normalize(s.entries);
                if !entries.is_empty() {
                    out.push(Entry::Submenu(Submenu {
                        label: s.label,
                        entries,
                    }));
                }
            }
            item => out.push(item),
        }
    }
    while matches!(out.last(), Some(Entry::Separator)) {
        out.pop();
    }
    out
}

/// What [`Nav::activate`] decided.
#[derive(Clone, Debug, PartialEq)]
pub enum Activation {
    /// An enabled item: run it.
    Run(SharedString),
    /// A submenu item: its submenu opened.
    OpenedSubmenu,
    Nothing,
}

/// Which item is focused in each open panel: `levels[0]` in the menu, `levels[k]` in the
/// submenu opened from `levels[k - 1]`'s item.
#[derive(Clone, Debug, PartialEq)]
pub struct Nav {
    levels: Vec<Option<usize>>,
}

impl Default for Nav {
    fn default() -> Self {
        Nav { levels: vec![None] }
    }
}

/// The entries of the panel at `depth`: the root, or the submenu of the item each shallower
/// level has focused.
fn entries_at<'a>(root: &'a [Entry], levels: &[Option<usize>], depth: usize) -> &'a [Entry] {
    let mut current = root;
    for level in levels.iter().take(depth) {
        match level.and_then(|i| current.get(i)) {
            Some(Entry::Submenu(s)) => current = &s.entries,
            _ => return &[],
        }
    }
    current
}

/// The next focusable entry from `from` in direction `dir` (±1), wrapping around, as the
/// action bar does: with nothing focused, down finds the first and up the last.
fn step(entries: &[Entry], from: Option<usize>, dir: isize) -> Option<usize> {
    let n = entries.len() as isize;
    if n == 0 {
        return None;
    }
    let start = from.map_or(if dir > 0 { n - 1 } else { 0 }, |i| i as isize);
    (1..=n)
        .map(|k| (start + dir * k).rem_euclid(n) as usize)
        .find(|&i| entries[i].focusable())
}

impl Nav {
    /// How many panels are open.
    pub fn depth(&self) -> usize {
        self.levels.len()
    }

    /// The focused entry of panel `level`.
    pub fn focused(&self, level: usize) -> Option<usize> {
        self.levels.get(level).copied().flatten()
    }

    fn deepest(&self) -> usize {
        self.levels.len() - 1
    }

    /// Down (`dir` 1) or up (-1) in the deepest panel.
    pub fn move_focus(&mut self, root: &[Entry], dir: isize) {
        let level = self.deepest();
        let entries = entries_at(root, &self.levels, level);
        if let Some(i) = step(entries, self.levels[level], dir) {
            self.levels[level] = Some(i);
        }
    }

    /// Home / End: the first or last focusable entry of the deepest panel.
    pub fn focus_edge(&mut self, root: &[Entry], last: bool) {
        let level = self.deepest();
        let entries = entries_at(root, &self.levels, level);
        let found = if last {
            entries.iter().rposition(Entry::focusable)
        } else {
            entries.iter().position(Entry::focusable)
        };
        if found.is_some() {
            self.levels[level] = found;
        }
    }

    /// The pointer moved onto entry `index` of panel `level`. Returns whether the focus moved.
    pub fn hover(&mut self, root: &[Entry], level: usize, index: usize) -> bool {
        let entries = entries_at(root, &self.levels, level);
        if level >= self.levels.len()
            || !entries.get(index).is_some_and(Entry::focusable)
            || self.levels[level] == Some(index)
        {
            return false;
        }
        self.levels[level] = Some(index);
        true
    }

    /// The pointer left the menu: the deepest panel's focus clears, unless it is the item
    /// whose submenu is open.
    pub fn clear_hover(&mut self, level: usize) {
        if level + 1 == self.levels.len() {
            self.levels[level] = None;
        }
    }

    /// Opens the submenu of the deepest panel's focused item. From the keyboard its first
    /// entry is focused; from the pointer nothing is. Returns whether one opened.
    pub fn open_submenu(&mut self, root: &[Entry], keyboard: bool) -> bool {
        let level = self.deepest();
        let entries = entries_at(root, &self.levels, level);
        let Some(Entry::Submenu(s)) = self.levels[level].and_then(|i| entries.get(i)) else {
            return false;
        };
        let first = keyboard
            .then(|| s.entries.iter().position(Entry::focusable))
            .flatten();
        self.levels.push(first);
        true
    }

    /// Opens the submenu of entry `index` in panel `level`, closing whatever is open deeper.
    pub fn open_submenu_at(&mut self, root: &[Entry], level: usize, index: usize) {
        self.levels.truncate(level + 1);
        if level < self.levels.len() {
            self.levels[level] = Some(index);
            self.open_submenu(root, false);
        }
    }

    /// Closes the panels deeper than `level`.
    pub fn close_below(&mut self, level: usize) -> bool {
        let before = self.levels.len();
        self.levels.truncate(level + 1);
        before != self.levels.len()
    }

    /// Closes the deepest submenu (Left, Escape). Returns false at the menu itself.
    pub fn close_submenu(&mut self) -> bool {
        if self.levels.len() > 1 {
            self.levels.pop();
            true
        } else {
            false
        }
    }

    /// Enter, Space or a click on the focused entry of the deepest panel.
    pub fn activate(&mut self, root: &[Entry]) -> Activation {
        let level = self.deepest();
        self.activate_at(root, level, self.levels[level])
    }

    /// A click on entry `index` of panel `level`.
    pub fn activate_at(
        &mut self,
        root: &[Entry],
        level: usize,
        index: Option<usize>,
    ) -> Activation {
        let entries = entries_at(root, &self.levels, level);
        match index.and_then(|i| entries.get(i)) {
            Some(Entry::Item(item)) if item.enabled => Activation::Run(item.id.clone()),
            Some(Entry::Submenu(_)) if level < self.levels.len() => {
                self.levels.truncate(level + 1);
                self.levels[level] = index;
                self.open_submenu(root, true);
                Activation::OpenedSubmenu
            }
            _ => Activation::Nothing,
        }
    }
}

/// A width and a height.
pub type Size<T> = (T, T);

/// A rectangle in window coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fit {
    Ok,
    Flipped,
    Overlap,
}

/// VS Code `nIe`: where a view of `view` along one axis goes in a viewport of `viewport`,
/// next to the anchor span `offset..offset + size`. `before` lays it out after the anchor
/// (below, or to the right), flipping to the other side when it does not fit and covering the
/// anchor as a last resort. `align` aligns it to the anchor's start instead of avoiding the
/// anchor.
pub fn layout_axis(
    viewport: f32,
    view: f32,
    offset: f32,
    size: f32,
    before: bool,
    align: bool,
) -> (f32, Fit) {
    let (after_boundary, before_boundary) = if align {
        (offset, offset + size)
    } else {
        (offset + size, offset)
    };
    if before {
        if view <= viewport - after_boundary {
            (after_boundary, Fit::Ok)
        } else if view <= before_boundary {
            (before_boundary - view, Fit::Flipped)
        } else {
            ((viewport - view).max(0.), Fit::Overlap)
        }
    } else if view <= before_boundary {
        (before_boundary - view, Fit::Ok)
    } else if view <= viewport - after_boundary && before_boundary < view / 2. {
        (after_boundary, Fit::Flipped)
    } else {
        (0., Fit::Overlap)
    }
}

/// VS Code's context view layout (`D0e` with the defaults a context menu uses): the menu
/// opens below the anchor, left aligned with it; flipped above when it does not fit, and
/// shifted left when it would pass the window's right edge.
pub fn place(viewport: Size<f32>, view: Size<f32>, anchor: Rect) -> (f32, f32) {
    let (top, _) = layout_axis(viewport.1, view.1, anchor.y, anchor.h, true, false);
    // "If view intersects vertically with anchor, we must avoid the anchor."
    let intersects = top < anchor.y + anchor.h && anchor.y < top + view.1;
    let (left, _) = layout_axis(viewport.0, view.0, anchor.x, anchor.w, true, !intersects);
    (left, top)
}

/// `Menu.calculateSubmenuMenuLayout`: a submenu of `view` size opens to the right of its
/// parent item `item` (that item's box, the parent's padding included above and below),
/// aligned with it; to the left when there is no room, and 10px inside the item when there
/// is room on neither side.
pub fn place_submenu(viewport: Size<f32>, view: Size<f32>, mut item: Rect) -> (f32, f32) {
    let (mut left, _) = layout_axis(viewport.0, view.0, item.x, item.w, true, false);
    if left >= item.x && left < item.x + item.w {
        if item.x + SUBMENU_OVERLAP + view.0 <= viewport.0 {
            left = item.x + SUBMENU_OVERLAP;
        }
        item.y += SUBMENU_OVERLAP;
        item.h = 0.;
    }
    let (mut top, _) = layout_axis(viewport.1, view.1, item.y, 0., true, false);
    if top + view.1 == item.y && top + item.h + view.1 <= viewport.1 {
        top += item.h;
    }
    (left, top)
}

/// The size of a panel's content: its widest row. `text_width` measures a string in the
/// menu font.
pub fn panel_width(entries: &[Entry], text_width: &mut dyn FnMut(&str) -> f32) -> f32 {
    let mut widest: f32 = 0.;
    for entry in entries {
        let row = match entry {
            Entry::Separator => 0.,
            Entry::Item(i) => {
                // label + keybinding, each with `padding: 0 2em`
                let label = TEXT_PADDING * 2. + text_width(&i.label);
                let keys = i
                    .keybinding
                    .as_ref()
                    .map_or(0., |k| TEXT_PADDING * 2. + text_width(k));
                label + keys
            }
            Entry::Submenu(s) => TEXT_PADDING * 2. + text_width(&s.label) + SUBMENU_INDICATOR_WIDTH,
        };
        widest = widest.max(row);
    }
    // `.monaco-menu{min-width:160px}` is the content box inside the border.
    (widest + ITEM_MARGIN * 2.).max(MIN_WIDTH) + BORDER * 2.
}

/// A panel's height without any `max-height`: border, padding and rows.
pub fn panel_height(entries: &[Entry]) -> f32 {
    BORDER * 2. + PADDING_Y * 2. + entries.iter().map(Entry::height).sum::<f32>()
}

/// Where entry `index`'s box starts, from the panel's top edge.
pub fn entry_top(entries: &[Entry], index: usize) -> f32 {
    BORDER + PADDING_Y + entries.iter().take(index).map(Entry::height).sum::<f32>()
}

/// The colours of a menu, resolved by the host from the theme (`menu.*`).
#[derive(Clone, Debug)]
pub struct MenuStyle {
    pub font_family: SharedString,
    pub background: Hsla,
    pub foreground: Hsla,
    pub selection_background: Hsla,
    pub selection_foreground: Hsla,
    /// The outline of the keyboard-focused item (`menu.selectionBorder`); none when the
    /// theme does not define it (Dark Modern), as in VS Code.
    pub selection_border: Option<Hsla>,
    pub separator: Hsla,
    pub border: Hsla,
    pub disabled_foreground: Hsla,
}

/// What the host hears.
#[derive(Clone, Debug)]
pub enum ContextMenuEvent {
    /// An enabled item was chosen; the menu is finished.
    Activate(SharedString),
    /// Escape, or the menu lost the focus.
    Dismiss,
    /// A right press outside the menu, which the block took: the menu is finished, and the
    /// host replays the press once the block is gone so that it reaches what is under it.
    PressedOutside(MouseDownEvent),
}

impl PartialEq for ContextMenuEvent {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Activate(a), Self::Activate(b)) => a == b,
            (Self::Dismiss, Self::Dismiss) => true,
            (Self::PressedOutside(a), Self::PressedOutside(b)) => {
                a.position == b.position && a.button == b.button
            }
            _ => false,
        }
    }
}

pub struct ContextMenu {
    entries: Vec<Entry>,
    style: MenuStyle,
    anchor: Rect,
    nav: Nav,
    focus_handle: FocusHandle,
    /// The last interaction was the keyboard: the focused item shows its outline.
    keyboard: bool,
    /// Mouse-up clicks run items (see [`MOUSE_UP_ARM_DELAY`]).
    armed: bool,
    /// Bumped to cancel the pending submenu timers.
    timers: u64,
    last_pointer: Option<Point<Pixels>>,
    /// Each panel's scroll position: a panel taller than the window scrolls.
    scrolls: std::cell::RefCell<Vec<gpui::ScrollHandle>>,
    _subscriptions: Vec<gpui::Subscription>,
}

impl EventEmitter<ContextMenuEvent> for ContextMenu {}

impl Focusable for ContextMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// Whether an open menu uses `keystroke` itself (the arrows, Home/End and Page keys, Enter and
/// Space, Escape): the host's keybindings must leave those to it. `ActionBar` does the same in
/// VS Code, where every other key goes on to the keybinding service as usual. Keep in step
/// with the match in `ContextMenu::key_down`.
pub fn handles_keystroke(keystroke: &gpui::Keystroke) -> bool {
    let m = keystroke.modifiers;
    let plain = !(m.control || m.platform || m.alt || m.function);
    match keystroke.key.as_str() {
        "down" | "up" => !m.platform && !m.control && !m.alt,
        "home" | "pageup" | "end" | "pagedown" => true,
        "enter" | "space" | "right" | "left" | "escape" => plain,
        _ => false,
    }
}

impl ContextMenu {
    /// A menu of `entries` anchored at `anchor` (window coordinates). Separators and empty
    /// submenus are tidied away; the caller focuses [`Focusable::focus_handle`].
    pub fn new(
        entries: Vec<Entry>,
        anchor: Rect,
        style: MenuStyle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        // VS Code hides the menu when it blurs.
        let blur = cx.on_focus_out(&focus_handle, window, |_, _, _, cx| {
            cx.emit(ContextMenuEvent::Dismiss);
        });
        // VS Code hides the menu when the window is resized (`canRelayout: false`).
        let viewport = window.viewport_size();
        let resize = cx.observe_window_bounds(window, move |_, window, cx| {
            if window.viewport_size() != viewport {
                cx.emit(ContextMenuEvent::Dismiss);
            }
        });
        let mut this = Self {
            entries: normalize(entries),
            style,
            anchor,
            nav: Nav::default(),
            focus_handle,
            keyboard: false,
            armed: false,
            timers: 0,
            last_pointer: None,
            scrolls: Default::default(),
            _subscriptions: vec![blur, resize],
        };
        this.arm_mouse_up(window, cx);
        this
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entries shown, separators tidied.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn nav(&self) -> &Nav {
        &self.nav
    }

    fn arm_mouse_up(&mut self, window: &Window, cx: &mut Context<Self>) {
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(MOUSE_UP_ARM_DELAY).await;
            crate::busy::update_when_free(handle, &this, cx, |menu, _| menu.armed = true).await;
        })
        .detach();
    }

    /// A schedule that runs `f` after `delay` unless the menu's timers are cancelled first.
    fn after(
        &mut self,
        delay: Duration,
        window: &Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        self.timers += 1;
        let generation = self.timers;
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            crate::busy::update_when_free(handle, &this, cx, move |menu, cx| {
                if menu.timers == generation {
                    f(menu, cx);
                }
            })
            .await;
        })
        .detach();
    }

    fn font(&self) -> gpui::Font {
        gpui::font(self.style.font_family.clone())
    }

    fn text_width(&self, window: &Window, text: &str) -> f32 {
        if text.is_empty() {
            return 0.;
        }
        let run = gpui::TextRun {
            len: text.len(),
            font: self.font(),
            color: self.style.foreground,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window
            .text_system()
            .shape_line(text.to_string().into(), px(FONT_SIZE), &[run], None)
            .width
            .as_f32()
    }

    /// The window rectangle of each open panel, outermost first.
    pub fn panel_rects(&self, window: &Window) -> Vec<Rect> {
        let viewport = window.viewport_size();
        let viewport = (viewport.width.as_f32(), viewport.height.as_f32());
        let max_height = (viewport.1 - MAX_HEIGHT_MARGIN).max(10.);
        let mut measure = |text: &str| self.text_width(window, text);
        let mut rects: Vec<Rect> = Vec::new();
        for depth in 0..self.nav.levels.len() {
            let entries = entries_at(&self.entries, &self.nav.levels, depth);
            let w = panel_width(entries, &mut measure);
            let h = panel_height(entries).min(max_height);
            let (x, y) = match depth {
                0 => place(viewport, (w, h), self.anchor),
                _ => {
                    let parent = rects[depth - 1];
                    let parent_entries = entries_at(&self.entries, &self.nav.levels, depth - 1);
                    let index = self.nav.levels[depth - 1].unwrap_or(0);
                    // The item's box spans the panel inside its border; the layout takes it
                    // with the parent's padding above and below.
                    let top = parent.y + entry_top(parent_entries, index);
                    let item = Rect::new(
                        parent.x + BORDER,
                        top - PADDING_Y,
                        parent.w - BORDER * 2.,
                        ITEM_HEIGHT + PADDING_Y * 2.,
                    );
                    place_submenu(viewport, (w, h), item)
                }
            };
            rects.push(Rect::new(x, y, w, h));
        }
        rects
    }

    fn run(&mut self, activation: Activation, cx: &mut Context<Self>) {
        match activation {
            Activation::Run(id) => cx.emit(ContextMenuEvent::Activate(id)),
            Activation::OpenedSubmenu => {
                self.timers += 1;
            }
            Activation::Nothing => {}
        }
        cx.notify();
    }

    fn key_down(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        let key = ev.keystroke.key.as_str();
        let plain = !(m.control || m.platform || m.alt || m.function);
        self.keyboard = true;
        self.timers += 1;
        match key {
            "down" | "up" if !m.platform && !m.control && !m.alt => {
                self.nav
                    .move_focus(&self.entries, if key == "down" { 1 } else { -1 });
            }
            "home" | "pageup" => self.nav.focus_edge(&self.entries, false),
            "end" | "pagedown" => self.nav.focus_edge(&self.entries, true),
            "enter" | "space" if plain => {
                let a = self.nav.activate(&self.entries);
                self.run(a, cx);
            }
            "right" if plain => {
                self.nav.open_submenu(&self.entries, true);
            }
            "left" if plain => {
                self.nav.close_submenu();
            }
            // Escape closes a submenu first, then the menu.
            "escape" if plain && !self.nav.close_submenu() => {
                cx.emit(ContextMenuEvent::Dismiss);
            }
            // Anything else does nothing, and does not reach what is under the menu (the
            // host's keybindings still see it first).
            _ => {}
        }
        // The focused entry stays in view when a key moved it.
        let level = self.nav.depth() - 1;
        if let Some(ix) = self.nav.focused(level) {
            self.scroll_handle(level).scroll_to_item(ix);
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Panel `level`'s scroll handle.
    fn scroll_handle(&self, level: usize) -> gpui::ScrollHandle {
        let mut scrolls = self.scrolls.borrow_mut();
        while scrolls.len() <= level {
            scrolls.push(gpui::ScrollHandle::new());
        }
        scrolls[level].clone()
    }

    fn mouse_move(
        &mut self,
        level: usize,
        index: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // VS Code ignores a mousemove without movement (the menu appearing under a still
        // pointer must not select an item).
        if self.last_pointer.replace(position) == Some(position) {
            return;
        }
        self.keyboard = false;
        let depth = self.nav.levels.len();
        if depth > 1 && level + 1 == depth {
            // The pointer is in the open submenu: the parent's pending close is off.
            self.timers += 1;
        }
        if !self.nav.hover(&self.entries, level, index) {
            cx.notify();
            return;
        }
        self.timers += 1;
        let is_submenu = entries_at(&self.entries, &self.nav.levels, level)
            .get(index)
            .is_some_and(|e| matches!(e, Entry::Submenu(_)));
        if is_submenu {
            self.after(SUBMENU_OPEN_DELAY, window, cx, move |menu, cx| {
                menu.nav.open_submenu_at(&menu.entries, level, index);
                cx.notify();
            });
        } else if level + 1 < depth {
            self.after(SUBMENU_CLOSE_DELAY, window, cx, move |menu, cx| {
                if menu.nav.close_below(level) {
                    cx.notify();
                }
            });
        }
        cx.notify();
    }

    fn click(&mut self, level: usize, index: usize, cx: &mut Context<Self>) {
        if !self.armed {
            return;
        }
        let a = self.nav.activate_at(&self.entries, level, Some(index));
        self.run(a, cx);
    }

    /// A right press outside hides the menu and then lands on what is under it, which
    /// shows its own menu (VS Code: the block goes away on `mousedown` and the `contextmenu`
    /// event reaches the element below).
    fn right_press_outside(
        &mut self,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (x, y) = (ev.position.x.as_f32(), ev.position.y.as_f32());
        if self.panel_rects(window).iter().any(|r| r.contains(x, y)) {
            return;
        }
        cx.stop_propagation();
        cx.emit(ContextMenuEvent::PressedOutside(ev.clone()));
    }

    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let rects = self.panel_rects(window);
        let (x, y) = (ev.position.x.as_f32(), ev.position.y.as_f32());
        if rects.iter().any(|r| r.contains(x, y)) {
            return;
        }
        // A press outside dismisses; a left press is swallowed (VS Code's
        // `context-view-block`). A right press is the block's: it hides the menu and then
        // goes on to reopen a menu below ([`ContextMenu::right_press_outside`]).
        if ev.button == MouseButton::Right {
            return;
        }
        cx.stop_propagation();
        cx.emit(ContextMenuEvent::Dismiss);
    }

    fn render_panel(
        &self,
        level: usize,
        rect: Rect,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let s = &self.style;
        let entries = entries_at(&self.entries, &self.nav.levels, level);
        let focused = self.nav.focused(level);
        let rows: Vec<_> = entries
            .iter()
            .enumerate()
            .map(|(i, entry)| match entry {
                Entry::Separator => div()
                    .w_full()
                    .h(px(SEPARATOR_HEIGHT))
                    .flex_none()
                    .py(px(SEPARATOR_MARGIN))
                    .child(div().w_full().h(px(1.)).bg(s.separator))
                    .into_any_element(),
                Entry::Item(_) | Entry::Submenu(_) => {
                    let (label, keys, enabled, submenu, checked) = match entry {
                        Entry::Item(it) => (
                            &it.label,
                            it.keybinding.as_ref(),
                            it.enabled,
                            false,
                            it.checked,
                        ),
                        Entry::Submenu(sub) => (&sub.label, None, true, true, false),
                        Entry::Separator => unreachable!(),
                    };
                    let on = focused == Some(i) && enabled;
                    let fg = if !enabled {
                        s.disabled_foreground
                    } else if on {
                        s.selection_foreground
                    } else {
                        s.foreground
                    };
                    let id = level * 1000 + i;
                    div()
                        .id(("context-menu-item", id))
                        .debug_selector(move || format!("context-menu-item-{level}-{i}"))
                        .relative()
                        .flex_none()
                        .mx(px(ITEM_MARGIN))
                        .h(px(ITEM_HEIGHT))
                        .flex()
                        .items_center()
                        .rounded(px(ITEM_RADIUS))
                        .text_color(fg)
                        .when(on, |d| d.bg(s.selection_background))
                        // `.menu-item-check{position:absolute;width:1em;height:100%}`, shown
                        // for `.checked`, its codicon centred in it.
                        .when(checked, |d| {
                            d.child(
                                div()
                                    .debug_selector(move || {
                                        format!("context-menu-check-{level}-{i}")
                                    })
                                    .absolute()
                                    .left_0()
                                    .top_0()
                                    .w(px(FONT_SIZE))
                                    .h_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(nv_icons::icon(
                                        nv_icons::Icon::Check,
                                        px(CHECK_SIZE),
                                        fg,
                                    )),
                            )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px(px(TEXT_PADDING))
                                .whitespace_nowrap()
                                .child(label.clone()),
                        )
                        .children(keys.map(|k| {
                            div()
                                .flex_none()
                                .px(px(TEXT_PADDING))
                                .whitespace_nowrap()
                                // Only the label takes `disabledForeground`; the keybinding
                                // keeps the menu colour at `opacity: .4`.
                                .when(!enabled, |d| {
                                    d.text_color(s.foreground).opacity(DISABLED_OPACITY)
                                })
                                .when(enabled && !on, |d| d.opacity(DIM_OPACITY))
                                .child(k.clone())
                        }))
                        .when(submenu, |d| {
                            d.child(
                                div()
                                    .relative()
                                    .flex_none()
                                    .w(px(SUBMENU_INDICATOR_WIDTH))
                                    .h_full()
                                    .child(
                                        div()
                                            .absolute()
                                            .right(px(CHEVRON_RIGHT))
                                            .top_0()
                                            .h_full()
                                            .flex()
                                            .items_center()
                                            .opacity(DIM_OPACITY)
                                            .child(chevron(fg)),
                                    ),
                            )
                        })
                        .when_some(
                            s.selection_border.filter(|_| on && self.keyboard),
                            |d, border| {
                                // `outline: 1px solid menu.selectionBorder; outline-offset: -1px`
                                // for keyboard focus (`:focus-visible`) only.
                                d.child(
                                    div()
                                        .debug_selector(move || {
                                            format!("context-menu-outline-{level}-{i}")
                                        })
                                        .absolute()
                                        .inset_0()
                                        .rounded(px(ITEM_RADIUS))
                                        .border_1()
                                        .border_color(border),
                                )
                            },
                        )
                        .on_mouse_move(cx.listener(move |menu, ev: &MouseMoveEvent, window, cx| {
                            menu.mouse_move(level, i, ev.position, window, cx)
                        }))
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(move |menu, _, _, cx| {
                                cx.stop_propagation();
                                menu.click(level, i, cx)
                            }),
                        )
                        .into_any_element()
                }
            })
            .collect();
        let shadow = BoxShadow {
            color: hsla(0., 0., 0., 0.14),
            offset: point(px(0.), px(0.)),
            blur_radius: px(12.),
            spread_radius: px(0.),
            inset: false,
        };
        div()
            .id(("context-menu", level))
            .debug_selector(move || format!("context-menu-{level}"))
            .absolute()
            .left(px(rect.x))
            .top(px(rect.y))
            .w(px(rect.w))
            .h(px(rect.h))
            .occlude()
            .on_hover({
                let menu = cx.entity();
                move |hovered, _, cx| {
                    // `MOUSE_OUT` leaving the menu clears the focused item.
                    if !*hovered {
                        menu.update(cx, |menu, cx| {
                            menu.nav.clear_hover(level);
                            cx.notify();
                        });
                    }
                }
            })
            .overflow_hidden()
            .rounded(px(RADIUS))
            .border_1()
            .border_color(s.border)
            .bg(s.background)
            .shadow(vec![shadow])
            .font_family(s.font_family.clone())
            .text_size(px(FONT_SIZE))
            .text_color(s.foreground)
            .child(
                div()
                    .id(("context-menu-scroll", level))
                    .size_full()
                    .py(px(PADDING_Y))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll_handle(level))
                    .flex()
                    .flex_col()
                    .children(rows),
            )
    }
}

fn chevron(color: Hsla) -> impl IntoElement {
    nv_icons::icon(nv_icons::Icon::ChevronRight, px(CHEVRON_SIZE), color)
}

impl Render for ContextMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rects = self.panel_rects(window);
        let panels: Vec<_> = rects
            .iter()
            .enumerate()
            .map(|(level, rect)| self.render_panel(level, *rect, cx))
            .collect();
        div()
            .id("context-menu-root")
            .track_focus(&self.focus_handle)
            .key_context("ContextMenu")
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down_out(cx.listener(Self::mouse_down))
            .absolute()
            .top_0()
            .left_0()
            .size_0()
            // `context-view-block`: nothing under the menu reacts to the pointer or the
            // wheel while it is open.
            .child(
                div()
                    .id("context-menu-block")
                    .debug_selector(|| "context-menu-block".into())
                    .absolute()
                    .top_0()
                    .left_0()
                    .w(window.viewport_size().width)
                    .h(window.viewport_size().height)
                    .occlude()
                    .on_mouse_down(MouseButton::Right, cx.listener(Self::right_press_outside)),
            )
            .children(panels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items() -> Vec<Entry> {
        vec![
            Entry::item("a", "Alpha"),
            Entry::Separator,
            Entry::item("b", "Beta").disabled(),
            Entry::item("c", "Gamma"),
            Entry::submenu(
                "More",
                vec![Entry::item("d", "Delta"), Entry::item("e", "Echo")],
            ),
        ]
    }

    #[test]
    fn separators_at_the_ends_and_doubled_are_dropped() {
        let n = normalize(vec![
            Entry::Separator,
            Entry::item("a", "A"),
            Entry::Separator,
            Entry::Separator,
            Entry::item("b", "B"),
            Entry::Separator,
        ]);
        assert_eq!(n.len(), 3);
        assert_eq!(n[1], Entry::Separator);
    }

    #[test]
    fn empty_submenus_are_dropped() {
        let n = normalize(vec![
            Entry::item("a", "A"),
            Entry::submenu("Nothing", vec![Entry::Separator]),
        ]);
        assert_eq!(n.len(), 1);
    }

    #[test]
    fn down_and_up_skip_separators_and_disabled_items_and_wrap() {
        let root = items();
        let mut nav = Nav::default();
        nav.move_focus(&root, 1);
        assert_eq!(nav.focused(0), Some(0));
        nav.move_focus(&root, 1);
        assert_eq!(
            nav.focused(0),
            Some(3),
            "separator and disabled Beta skipped"
        );
        nav.move_focus(&root, 1);
        assert_eq!(nav.focused(0), Some(4));
        nav.move_focus(&root, 1);
        assert_eq!(nav.focused(0), Some(0), "wraps to the first");
        nav.move_focus(&root, -1);
        assert_eq!(nav.focused(0), Some(4), "wraps to the last");
    }

    #[test]
    fn up_with_nothing_focused_finds_the_last() {
        let root = items();
        let mut nav = Nav::default();
        nav.move_focus(&root, -1);
        assert_eq!(nav.focused(0), Some(4));
    }

    #[test]
    fn home_and_end_find_the_first_and_last_focusable() {
        let root = items();
        let mut nav = Nav::default();
        nav.focus_edge(&root, true);
        assert_eq!(nav.focused(0), Some(4));
        nav.focus_edge(&root, false);
        assert_eq!(nav.focused(0), Some(0));
    }

    #[test]
    fn right_opens_a_submenu_with_its_first_item_and_left_closes_it() {
        let root = items();
        let mut nav = Nav::default();
        nav.focus_edge(&root, true);
        assert!(nav.open_submenu(&root, true));
        assert_eq!((nav.depth(), nav.focused(1)), (2, Some(0)));
        nav.move_focus(&root, 1);
        assert_eq!(nav.focused(1), Some(1));
        assert!(nav.close_submenu());
        assert_eq!(
            (nav.depth(), nav.focused(0)),
            (1, Some(4)),
            "parent keeps its item"
        );
        assert!(
            !nav.close_submenu(),
            "the menu itself does not close that way"
        );
    }

    #[test]
    fn right_on_a_plain_item_opens_nothing() {
        let root = items();
        let mut nav = Nav::default();
        nav.move_focus(&root, 1);
        assert!(!nav.open_submenu(&root, true));
        assert_eq!(nav.depth(), 1);
    }

    #[test]
    fn activating_runs_enabled_items_and_opens_submenus() {
        let root = items();
        let mut nav = Nav::default();
        assert_eq!(nav.activate(&root), Activation::Nothing, "nothing focused");
        nav.move_focus(&root, 1);
        assert_eq!(nav.activate(&root), Activation::Run("a".into()));
        assert_eq!(
            nav.activate_at(&root, 0, Some(2)),
            Activation::Nothing,
            "disabled"
        );
        assert_eq!(
            nav.activate_at(&root, 0, Some(4)),
            Activation::OpenedSubmenu
        );
        assert_eq!(
            nav.activate(&root),
            Activation::Run("d".into()),
            "a click opens the submenu on its first item"
        );
    }

    #[test]
    fn hovering_skips_separators_and_disabled_items() {
        let root = items();
        let mut nav = Nav::default();
        assert!(!nav.hover(&root, 0, 1));
        assert!(!nav.hover(&root, 0, 2));
        assert!(nav.hover(&root, 0, 3));
        assert!(!nav.hover(&root, 0, 3), "same item: no change");
    }

    // The layout cases below are `D0e`/`nIe` worked by hand for a 1000x800 window.
    const WINDOW: Size<f32> = (1000., 800.);

    #[test]
    fn a_menu_opens_below_the_anchor_aligned_to_its_left() {
        let (x, y) = place(WINDOW, (200., 100.), Rect::new(300., 200., 2., 2.));
        assert_eq!((x, y), (300., 202.));
    }

    #[test]
    fn a_menu_without_room_below_opens_above_the_anchor() {
        let (x, y) = place(WINDOW, (200., 100.), Rect::new(300., 750., 2., 2.));
        assert_eq!((x, y), (300., 650.));
    }

    #[test]
    fn a_menu_without_room_to_the_right_ends_at_the_anchor() {
        let (x, _) = place(WINDOW, (200., 100.), Rect::new(900., 200., 2., 2.));
        assert_eq!(x, 902. - 200.);
    }

    #[test]
    fn a_menu_taller_than_both_sides_is_pushed_to_the_window_edge() {
        let (_, y) = place(WINDOW, (200., 700.), Rect::new(300., 400., 2., 2.));
        assert_eq!(y, 100.);
    }

    #[test]
    fn a_submenu_opens_to_the_right_of_its_item() {
        let item = Rect::new(300., 100., 200., 32.);
        assert_eq!(place_submenu(WINDOW, (150., 80.), item), (500., 100.));
    }

    #[test]
    fn a_submenu_without_room_on_the_right_opens_to_the_left() {
        let item = Rect::new(800., 100., 190., 32.);
        assert_eq!(place_submenu(WINDOW, (150., 80.), item), (650., 100.));
    }

    #[test]
    fn a_submenu_with_room_on_neither_side_sits_inside_its_item() {
        let item = Rect::new(60., 100., 90., 32.);
        let (x, y) = place_submenu((200., 800.), (120., 80.), item);
        assert_eq!(x, 70.);
        assert_eq!(y, 110.);
    }

    #[test]
    fn a_submenu_near_the_bottom_ends_where_its_item_ends() {
        let item = Rect::new(300., 760., 200., 32.);
        let (_, y) = place_submenu(WINDOW, (150., 80.), item);
        assert_eq!(y, 760. + 32. - 80.);
    }

    #[test]
    fn widths_follow_the_widest_row() {
        let entries = vec![
            Entry::item("a", "abcd"),
            Entry::item("b", "ab").with_keybinding("⌘K"),
            Entry::submenu("sub", vec![Entry::item("c", "c")]),
        ];
        // 20px per character.
        let mut m = |t: &str| t.chars().count() as f32 * 20.;
        // "ab" + "⌘K": (52 + 40) + (52 + 40) = 184 beats "abcd" (132) and the submenu item
        // (52 + 60 + 53.6); plus the item margins (8) and the border (2).
        assert_eq!(panel_width(&entries, &mut m), 184. + 8. + 2.);
    }

    #[test]
    fn a_narrow_menu_is_at_least_160_inside_its_border() {
        let entries = vec![Entry::item("a", "a")];
        let mut m = |t: &str| t.chars().count() as f32 * 10.;
        assert_eq!(panel_width(&entries, &mut m), 162.);
    }

    #[test]
    fn heights_count_border_padding_items_and_separators() {
        let e = items();
        assert_eq!(panel_height(&e), 2. + 8. + 4. * 24. + 11.);
        assert_eq!(entry_top(&e, 0), 5.);
        assert_eq!(entry_top(&e, 2), 5. + 24. + 11.);
    }
}
