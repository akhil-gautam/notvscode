//! Where the first window opens.
use crate::Workbench;
use gpui::Global;
use gpui::{
    App, AppContext, Bounds, Pixels, Size, TitlebarOptions, WindowBounds, WindowHandle,
    WindowOptions, point, px, size,
};
pub use nv_settings::NewWindowDimensions;
use nv_workspace::session::{Rect, SavedBounds, WindowMode, WindowPlan, restore_bounds};

/// Environment variable with explicit initial bounds, `x,y,w,h` in points from the display's
/// top-left (the parity capture pins the window with it).
pub const BOUNDS_ENV: &str = "NOTVSCODE_WINDOW_BOUNDS";
/// Environment variable that opens the window without activating the app or taking key
/// focus, so a capture never steals focus from the user's apps.
pub const BACKGROUND_ENV: &str = "NOTVSCODE_BACKGROUND";

/// The smallest size the window can be dragged to (`WindowMinimumSize`, panel at the bottom).
pub fn min_size() -> gpui::Size<Pixels> {
    let (width, height) = crate::layout::WINDOW_MIN_SIZE;
    size(px(width), px(height))
}

/// The first window's bounds: `spec` (see [`BOUNDS_ENV`]) when given, else VS Code's
/// `doGetNewWindowState` for a window without a workspace: [`crate::layout::DEFAULT_WINDOW`]
/// centred on `display` (`x = Math.round(bounds.x + bounds.width / 2 - width / 2)`, same for
/// y), then, when `work_area` is given (the display's visible frame, when it is the only
/// display), fitted into it like `validateWindowState`.
pub fn initial_bounds(
    display: Option<Bounds<Pixels>>,
    work_area: Option<Bounds<Pixels>>,
    spec: Option<&str>,
) -> Result<Bounds<Pixels>, String> {
    initial_bounds_sized(display, work_area, spec, crate::layout::DEFAULT_WINDOW)
}

/// [`initial_bounds`] for a window of `(width, height)`: the empty window's
/// [`crate::layout::DEFAULT_WINDOW`], or [`crate::layout::FOLDER_WINDOW`] for one that opens a
/// folder (`doGetNewWindowState`: `zi(void 0, hasWorkspace)`).
pub fn initial_bounds_sized(
    display: Option<Bounds<Pixels>>,
    work_area: Option<Bounds<Pixels>>,
    spec: Option<&str>,
    (w, h): (f32, f32),
) -> Result<Bounds<Pixels>, String> {
    if let Some(spec) = spec {
        let v: Vec<f32> = spec
            .split(',')
            .map(|p| p.trim().parse::<f32>())
            .collect::<Result<_, _>>()
            .map_err(|e| format!("{BOUNDS_ENV}={spec:?}: {e}"))?;
        let [x, y, w, h] = v[..] else {
            return Err(format!("{BOUNDS_ENV}={spec:?}: expected x,y,w,h"));
        };
        if w <= 0. || h <= 0. {
            return Err(format!("{BOUNDS_ENV}={spec:?}: empty size"));
        }
        return Ok(Bounds::new(point(px(x), px(y)), size(px(w), px(h))));
    }
    let (x, y) = display.map_or((0., 0.), |d| centre_on(d, w, h));
    Ok(fit_into(x, y, w, h, work_area))
}

/// The top-left of a `w` by `h` window centred on `display` (`Math.round` as in
/// `doGetNewWindowState`).
fn centre_on(display: Bounds<Pixels>, w: f32, h: f32) -> (f32, f32) {
    let (dx, dy) = (f32::from(display.origin.x), f32::from(display.origin.y));
    let (dw, dh) = (
        f32::from(display.size.width),
        f32::from(display.size.height),
    );
    (
        (dx + dw / 2. - w / 2.).round(),
        (dy + dh / 2. - h / 2.).round(),
    )
}

/// `validateWindowState` for a window of one display: moved and shrunk into the work area.
fn fit_into(
    mut x: f32,
    mut y: f32,
    mut w: f32,
    mut h: f32,
    work_area: Option<Bounds<Pixels>>,
) -> Bounds<Pixels> {
    if let Some(a) = work_area {
        let (ax, ay) = (f32::from(a.origin.x), f32::from(a.origin.y));
        let (aw, ah) = (f32::from(a.size.width), f32::from(a.size.height));
        // VS Code: `o.x<c.x&&(o.x=c.x),o.y<c.y&&(o.y=c.y)`, then
        // `o.width>c.width&&(o.width=c.width)` (and height), then
        // `o.x>c.x+c.width-128&&(o.x=c.x+c.width-o.width)` (and y), then the first step again.
        let inside = |x: &mut f32, y: &mut f32| {
            *x = x.max(ax);
            *y = y.max(ay);
        };
        inside(&mut x, &mut y);
        w = w.min(aw);
        h = h.min(ah);
        if x > ax + aw - 128. {
            x = ax + aw - w;
        }
        if y > ay + ah - 128. {
            y = ay + ah - h;
        }
        inside(&mut x, &mut y);
    }
    Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
}

fn rect_of(b: &Bounds<Pixels>) -> Rect {
    Rect {
        x: f32::from(b.origin.x),
        y: f32::from(b.origin.y),
        w: f32::from(b.size.width),
        h: f32::from(b.size.height),
    }
}

/// A saved window's bounds back on a connected display ([`restore_bounds`]), in the mode it was
/// in. A window that was fullscreen opens as a normal window at its normal bounds unless
/// `window.restoreFullscreen` is on.
pub fn restored_bounds(
    saved: SavedBounds,
    mode: WindowMode,
    restore_fullscreen: bool,
    displays: &[Bounds<Pixels>],
    primary: usize,
) -> WindowBounds {
    let rects: Vec<Rect> = displays.iter().map(rect_of).collect();
    let r = restore_bounds(saved, &rects, primary);
    let bounds = Bounds::new(point(px(r.x), px(r.y)), size(px(r.w), px(r.h)));
    match mode {
        WindowMode::Maximized => WindowBounds::Maximized(bounds),
        WindowMode::Fullscreen if restore_fullscreen => WindowBounds::Fullscreen(bounds),
        WindowMode::Normal | WindowMode::Fullscreen => WindowBounds::Windowed(bounds),
    }
}

/// How far `ensureNoOverlap` moves a window right and down for each open window that shares
/// its x or its y (main process `ensureNoOverlap`).
pub const NEW_WINDOW_OFFSET: f32 = 30.;

/// `ensureNoOverlap`: the origin moves by [`NEW_WINDOW_OFFSET`] on both axes until no open
/// window has the same x or the same y.
pub fn ensure_no_overlap(mut x: f32, mut y: f32, others: &[Bounds<Pixels>]) -> (f32, f32) {
    // Every step moves past at most `others.len()` shared coordinates: the loop ends, and the
    // cap keeps even NaN-sized input from spinning.
    for _ in 0..=others.len().saturating_mul(2) + 1 {
        if !others
            .iter()
            .any(|r| f32::from(r.origin.x) == x || f32::from(r.origin.y) == y)
        {
            break;
        }
        x += NEW_WINDOW_OFFSET;
        y += NEW_WINDOW_OFFSET;
    }
    (x, y)
}

/// The bounds of a new window opened while another is (`window.newWindowDimensions`, nls
/// 24796), as the main process's `doGetNewWindowState` computes them. `active` is the last
/// active window (its mode and bounds), `display` the display the window opens on,
/// `work_area` that display's visible frame when it is the only one, `size` the default size
/// and `others` the bounds of every open window.
/// - the base is `size` centred on `display`;
/// - `maximized` and `fullscreen` take that mode over the base bounds;
/// - `inherit` and `offset` copy the active window (its bounds and mode, but a fullscreen one
///   gives only the mode);
/// - every mode but `maximized`, `fullscreen` and `inherit` (and `offset` from a fullscreen
///   window) is then moved until it overlaps no open window ([`ensure_no_overlap`]);
/// - a windowed result is fitted into `work_area`.
pub fn window_bounds_for(
    mode: NewWindowDimensions,
    active: Option<WindowBounds>,
    display: Bounds<Pixels>,
    work_area: Option<Bounds<Pixels>>,
    size: Size<Pixels>,
    others: &[Bounds<Pixels>],
) -> WindowBounds {
    let (w, h) = (f32::from(size.width), f32::from(size.height));
    let (cx_, cy_) = centre_on(display, w, h);
    let centred = Bounds::new(point(px(cx_), px(cy_)), size);
    let mut state = WindowBounds::Windowed(centred);
    let mut overlap = true;
    match mode {
        NewWindowDimensions::Maximized => {
            state = WindowBounds::Maximized(centred);
            overlap = false;
        }
        NewWindowDimensions::Fullscreen => {
            state = WindowBounds::Fullscreen(centred);
            overlap = false;
        }
        NewWindowDimensions::Inherit | NewWindowDimensions::Offset => {
            if let Some(active) = active {
                if matches!(active, WindowBounds::Fullscreen(_)) {
                    state = WindowBounds::Fullscreen(centred);
                } else {
                    state = active;
                }
                overlap = !matches!(state, WindowBounds::Fullscreen(_))
                    && mode == NewWindowDimensions::Offset;
            }
        }
        NewWindowDimensions::Default => {}
    }
    if overlap && !others.is_empty() {
        let b = state.get_bounds();
        let (x, y) = ensure_no_overlap(f32::from(b.origin.x), f32::from(b.origin.y), others);
        let moved = Bounds::new(point(px(x), px(y)), b.size);
        state = match state {
            WindowBounds::Maximized(_) => WindowBounds::Maximized(moved),
            _ => WindowBounds::Windowed(moved),
        };
    }
    match state {
        WindowBounds::Windowed(b) => WindowBounds::Windowed(fit_into(
            f32::from(b.origin.x),
            f32::from(b.origin.y),
            f32::from(b.size.width),
            f32::from(b.size.height),
            work_area,
        )),
        other => other,
    }
}

/// The options every notvscode window opens with (the title bar is ours).
pub fn window_options(bounds: WindowBounds, focus: bool) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(bounds),
        titlebar: Some(TitlebarOptions {
            title: Some("notvscode".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(
                px(crate::layout::TRAFFIC_LIGHT_X),
                px(crate::layout::TRAFFIC_LIGHT_Y),
            )),
        }),
        app_owns_titlebar_drag: true,
        window_min_size: Some(min_size()),
        focus,
        ..Default::default()
    }
}

/// What every window of the process opens with: set once by the app, read by every way a
/// window opens (launch, a later launch, New Window, a Dock or drop open).
#[derive(Clone, Debug, Default)]
pub struct WindowEnv {
    /// `NOTVSCODE_WINDOW_BOUNDS`: pins the first window (the parity capture).
    pub bounds_spec: Option<String>,
    /// Open behind the user's apps without activating (captures).
    pub background: bool,
    /// Draw at the display's rate even while inactive (gpui holds an inactive window to
    /// 30 frames a second): the measuring runs open in the background.
    pub full_frame_rate: bool,
}

impl Global for WindowEnv {}

/// The display bounds, and the primary display's index among them.
fn displays(cx: &App) -> (Vec<Bounds<Pixels>>, usize) {
    let all = cx.displays();
    let primary = cx.primary_display().map(|d| d.id());
    let index = all
        .iter()
        .position(|d| Some(d.id()) == primary)
        .unwrap_or(0);
    (all.iter().map(|d| d.bounds()).collect(), index)
}

/// The bounds of every open window but the caller's (which is `anchor`).
fn open_window_bounds(cx: &mut App, anchor: Option<WindowBounds>) -> Vec<Bounds<Pixels>> {
    let mut out: Vec<Bounds<Pixels>> = anchor.iter().map(WindowBounds::get_bounds).collect();
    for w in cx.windows() {
        // A window that is being updated right now (the caller) is `anchor`.
        if let Ok(b) = w.update(cx, |_, window, _| window.bounds()) {
            out.push(b);
        }
    }
    out
}

/// The state of the last window that closed while no other stayed open (the bundle's
/// `lastClosedState`): a window opened with none open takes it.
pub(crate) struct LastClosedWindow(pub WindowBounds);
impl gpui::Global for LastClosedWindow {}

/// The bounds of a window with no saved state: the first of the process takes the default
/// ([`WindowEnv::bounds_spec`] pins it); a later one follows `window.newWindowDimensions`
/// ([`window_bounds_for`]) on the display of the window it opens from. `anchor` is that
/// window's state, else the last active one's. `folder` windows are [`FOLDER_WINDOW`] sized.
pub fn new_window_bounds(cx: &mut App, anchor: Option<WindowBounds>, folder: bool) -> WindowBounds {
    let size_pair = if folder {
        crate::layout::FOLDER_WINDOW
    } else {
        crate::layout::DEFAULT_WINDOW
    };
    let all = displays(cx).0;
    let primary = cx.primary_display();
    // The display the window opens on: the only one; else the active window's (macOS uses the
    // one nearest the cursor, which gpui does not give), else the primary.
    let on = |d: &Bounds<Pixels>, b: &Bounds<Pixels>| d.contains(&b.center());
    let others = open_window_bounds(cx, anchor);
    let another = cx
        .windows()
        .into_iter()
        .any(|w| w.downcast::<Workbench>().is_some());
    let active = anchor.or_else(|| {
        cx.active_window()
            .and_then(|w| w.update(cx, |_, window, _| window.window_bounds()).ok())
    });
    let display = if all.len() == 1 {
        all.first().copied()
    } else {
        active
            .and_then(|a| all.iter().find(|d| on(d, &a.get_bounds())).copied())
            .or_else(|| primary.as_ref().map(|d| d.bounds()))
    };
    let work_area = primary
        .as_ref()
        .filter(|_| all.len() == 1)
        .map(|d| d.visible_bounds());
    let spec = cx
        .try_global::<WindowEnv>()
        .and_then(|e| e.bounds_spec.clone());
    if !another {
        // `doGetNewWindowState` (MAIN 899400): with no window open, where the last one closed.
        if spec.is_none()
            && let Some(last) = cx.try_global::<LastClosedWindow>()
        {
            return last.0;
        }
        let spec_bounds = initial_bounds_sized(display, work_area, spec.as_deref(), size_pair)
            .or_else(|err| {
                tracing::error!(%err, "ignoring window bounds");
                initial_bounds_sized(display, work_area, None, size_pair)
            })
            .expect("default bounds");
        return WindowBounds::Windowed(spec_bounds);
    }
    let mode = crate::settings::app_settings(cx)
        .window
        .new_window_dimensions;
    let display =
        display.unwrap_or_else(|| Bounds::new(point(px(0.), px(0.)), size(px(1920.), px(1080.))));
    window_bounds_for(
        mode,
        active,
        display,
        work_area,
        size(px(size_pair.0), px(size_pair.1)),
        &others,
    )
}

/// Opens one window of `plan`, the one way every window opens (launch, a later launch, New
/// Window, a Dock, drop or Open Recent in a new window). The workbench is made empty;
/// `restore_session` then opens the folder (deciding trust first) and the tabs, so nothing
/// starts before it. `notvscode a b` opens every path like `code a b`: files open in tabs and
/// a missing one opens as a new file that the first save creates; files named without a folder
/// decide the trust of the empty window. When no file was named, `workbench.startupEditor`
/// applies (the bundle's `StartupPageRunner` runs in every window). `anchor` is the state of
/// the window this one opens from.
pub fn open_workbench_window(
    cx: &mut App,
    mut plan: WindowPlan,
    anchor: Option<WindowBounds>,
) -> Option<WindowHandle<Workbench>> {
    // A saved window whose backup id a live window holds (the session's `last_active` still
    // names a window that has switched folders since) gets a fresh one: two windows never
    // share a backup folder, where one's clean shutdown would delete the other's text.
    if let Some(session) = plan.session.as_mut()
        && backup_id_in_use(&session.backup_id, cx)
    {
        session.backup_id = nv_workspace::session::new_backup_id();
    }
    let settings = crate::settings::app_settings(cx);
    let background = cx.try_global::<WindowEnv>().is_some_and(|e| e.background);
    let saved = plan
        .session
        .as_ref()
        .and_then(|s| s.bounds.map(|b| (b, s.mode)));
    let bounds = match saved {
        Some((bounds, mode)) => {
            let (all, primary) = displays(cx);
            restored_bounds(
                bounds,
                mode,
                settings.window.restore_fullscreen,
                &all,
                primary,
            )
        }
        None => {
            let folder = plan.open_folder.is_some()
                || plan.session.as_ref().is_some_and(|s| s.folder.is_some());
            new_window_bounds(cx, anchor, folder)
        }
    };
    let mut options = window_options(bounds, !background);
    if cx
        .try_global::<WindowEnv>()
        .is_some_and(|e| e.full_frame_rate)
    {
        options.inactive_frame_interval = None;
    }
    let window = match cx.open_window(options, |window, cx| {
        cx.new(|cx| Workbench::new(window, cx))
    }) {
        Ok(handle) => handle,
        Err(err) => {
            tracing::error!(%err, "cannot open a window");
            return None;
        }
    };
    let opens_folder = plan.open_folder.is_some();
    let _ = window.update(cx, |wb, window, cx| {
        match plan.session {
            Some(session) => wb.restore_session(session, plan.restore_editors, window, cx),
            None => {
                if let Some(folder) = plan.open_folder.clone() {
                    wb.open_paths_or_folder(vec![folder], true, window, cx);
                }
            }
        }
        if !plan.open_files.is_empty() {
            if plan.open_folder.is_none() {
                wb.set_startup_files(plan.open_files.clone(), window, cx);
            }
            wb.open_paths_or_folder(plan.open_files, true, window, cx);
        } else {
            wb.apply_startup_editor(window, cx);
        }
        wb.settle_trust(opens_folder, cx);
    });
    Some(window)
}

/// Whether a live window has the backup id `id`. A window being updated now (the caller)
/// cannot be read, but it never opens a window from the saved session.
fn backup_id_in_use(id: &str, cx: &App) -> bool {
    !id.is_empty()
        && cx
            .windows()
            .into_iter()
            .filter_map(|w| w.downcast::<Workbench>())
            .any(|w| w.read(cx).is_ok_and(|wb| wb.session.backup_id == id))
}

/// A click on the Dock icon (`app.on("activate")`, MAIN 1141444): with no window open, an empty
/// window opens (`openEmptyWindow`); otherwise nothing happens here.
pub fn reopen(cx: &mut App) {
    let open = cx
        .windows()
        .into_iter()
        .any(|w| w.downcast::<Workbench>().is_some());
    if !open {
        open_new_window(cx, None);
    }
}

/// `workbench.action.newWindow`: an empty window (no restore, its own backup id, trusted by
/// `security.workspace.trust.emptyWindow`). `anchor` is the state of the window it is opened
/// from; the first window of the process ignores `window.newWindowDimensions`.
pub fn open_new_window(
    cx: &mut App,
    anchor: Option<WindowBounds>,
) -> Option<WindowHandle<Workbench>> {
    open_workbench_window(cx, WindowPlan::default(), anchor)
}
