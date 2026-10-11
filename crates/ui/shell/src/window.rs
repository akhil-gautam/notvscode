//! Where the first window opens.
use crate::Workbench;
use gpui::{
    App, AppContext, Bounds, Pixels, Size, TitlebarOptions, WindowBounds, WindowHandle,
    WindowOptions, point, px, size,
};
pub use nv_settings::NewWindowDimensions;
use nv_workspace::session::{Rect, SavedBounds, WindowMode, restore_bounds};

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
    let (mut w, mut h) = crate::layout::DEFAULT_WINDOW;
    let (mut x, mut y) = display.map_or((0., 0.), |d| {
        let (dx, dy) = (f32::from(d.origin.x), f32::from(d.origin.y));
        let (dw, dh) = (f32::from(d.size.width), f32::from(d.size.height));
        (
            (dx + dw / 2. - w / 2.).round(),
            (dy + dh / 2. - h / 2.).round(),
        )
    });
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
    Ok(Bounds::new(point(px(x), px(y)), size(px(w), px(h))))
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

/// How far `window.newWindowDimensions: offset` moves the new window right and down. The
/// main process computes it and it is not in the renderer bundle (unverified constant).
pub const NEW_WINDOW_OFFSET: f32 = 30.;

/// The bounds of a new window opened while another is (`window.newWindowDimensions`, nls
/// 24796, which only applies "when at least one window is already opened"). `active` is the
/// last active window; `work_area` the display's visible frame; `size` the default size.
/// - `default`: `size` centred on the work area.
/// - `inherit`: the active window's bounds.
/// - `offset`: the active window's bounds moved [`NEW_WINDOW_OFFSET`] right and down, kept
///   inside the work area (the size shrinks first when it cannot fit).
/// - `maximized`, `fullscreen`: that mode, restoring to the centred default size.
///
/// Without an active window every mode but the last two is `default`.
pub fn window_bounds_for(
    mode: NewWindowDimensions,
    active: Option<Bounds<Pixels>>,
    work_area: Bounds<Pixels>,
    size: Size<Pixels>,
) -> WindowBounds {
    let (ax, ay) = (f32::from(work_area.origin.x), f32::from(work_area.origin.y));
    let (aw, ah) = (
        f32::from(work_area.size.width),
        f32::from(work_area.size.height),
    );
    let centred = {
        let w = f32::from(size.width).min(aw);
        let h = f32::from(size.height).min(ah);
        let x = (ax + aw / 2. - w / 2.).round();
        let y = (ay + ah / 2. - h / 2.).round();
        Bounds::new(point(px(x), px(y)), gpui::size(px(w), px(h)))
    };
    match (mode, active) {
        (NewWindowDimensions::Maximized, _) => WindowBounds::Maximized(centred),
        (NewWindowDimensions::Fullscreen, _) => WindowBounds::Fullscreen(centred),
        (NewWindowDimensions::Inherit, Some(active)) => WindowBounds::Windowed(active),
        (NewWindowDimensions::Offset, Some(active)) => {
            let w = f32::from(active.size.width).min(aw);
            let h = f32::from(active.size.height).min(ah);
            let x = (f32::from(active.origin.x) + NEW_WINDOW_OFFSET)
                .min(ax + aw - w)
                .max(ax);
            let y = (f32::from(active.origin.y) + NEW_WINDOW_OFFSET)
                .min(ay + ah - h)
                .max(ay);
            WindowBounds::Windowed(Bounds::new(point(px(x), px(y)), gpui::size(px(w), px(h))))
        }
        (
            NewWindowDimensions::Default
            | NewWindowDimensions::Inherit
            | NewWindowDimensions::Offset,
            _,
        ) => WindowBounds::Windowed(centred),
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

/// The bounds a new window opens with: `window.newWindowDimensions` applies when a window is
/// already open (`anchor` is the one it is opened from, else the active one); the first window of
/// the process takes the default bounds.
pub fn new_window_bounds(cx: &mut App, anchor: Option<Bounds<Pixels>>) -> WindowBounds {
    let primary = cx.primary_display();
    let display = primary.as_ref().map(|d| d.bounds());
    let work_area = primary.as_ref().map(|d| d.visible_bounds());
    let another = cx
        .windows()
        .into_iter()
        .any(|w| w.downcast::<Workbench>().is_some());
    match (another, work_area) {
        (true, Some(area)) => {
            let mode = crate::settings::app_settings(cx)
                .window
                .new_window_dimensions;
            let active = anchor.or_else(|| {
                cx.active_window()
                    .and_then(|w| w.update(cx, |_, window, _| window.bounds()).ok())
            });
            window_bounds_for(mode, active, area, min_default_size())
        }
        _ => WindowBounds::Windowed(
            initial_bounds(
                display,
                work_area.filter(|_| cx.displays().len() == 1),
                None,
            )
            .expect("default bounds"),
        ),
    }
}

/// `workbench.action.newWindow`: an empty window (no restore, its own backup id, trusted by
/// `security.workspace.trust.emptyWindow`). `anchor` is the bounds of the window it is opened
/// from; the first window of the process ignores `window.newWindowDimensions`.
pub fn open_new_window(
    cx: &mut App,
    anchor: Option<Bounds<Pixels>>,
) -> Option<WindowHandle<Workbench>> {
    let bounds = new_window_bounds(cx, anchor);
    match cx.open_window(window_options(bounds, true), |window, cx| {
        cx.new(|cx| Workbench::new(window, cx))
    }) {
        Ok(handle) => Some(handle),
        Err(err) => {
            tracing::error!(%err, "cannot open a window");
            None
        }
    }
}

fn min_default_size() -> Size<Pixels> {
    let (w, h) = crate::layout::DEFAULT_WINDOW;
    size(px(w), px(h))
}
