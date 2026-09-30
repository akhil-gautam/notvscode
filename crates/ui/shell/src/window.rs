//! Where the first window opens.
use gpui::{Bounds, Pixels, point, px, size};

/// Environment variable with explicit initial bounds, `x,y,w,h` in points from the display's
/// top-left (the parity capture pins the window with it).
pub const BOUNDS_ENV: &str = "NOTVSCODE_WINDOW_BOUNDS";
/// Environment variable that opens the window without activating the app or taking key
/// focus, so a capture never steals focus from the user's apps.
pub const BACKGROUND_ENV: &str = "NOTVSCODE_BACKGROUND";

/// The first window's bounds: `spec` (see [`BOUNDS_ENV`]) when given, else
/// [`crate::layout::REFERENCE_WINDOW`] centred on `display` the way VS Code centres a new
/// window (`x = Math.round(bounds.x + bounds.width / 2 - width / 2)`, same for y).
pub fn initial_bounds(
    display: Option<Bounds<Pixels>>,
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
    let (w, h) = crate::layout::REFERENCE_WINDOW;
    let origin = display.map_or(point(px(0.), px(0.)), |d| {
        let (dx, dy) = (f32::from(d.origin.x), f32::from(d.origin.y));
        let (dw, dh) = (f32::from(d.size.width), f32::from(d.size.height));
        point(
            px((dx + dw / 2. - w / 2.).round()),
            px((dy + dh / 2. - h / 2.).round()),
        )
    });
    Ok(Bounds::new(origin, size(px(w), px(h))))
}
