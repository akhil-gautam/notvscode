//! The workbench's infinite progress bar (`ProgressBar.infinite()`): a bit 2% of the track wide
//! crosses it in 4 s, linearly, three times as wide halfway (VS Code 1.143.0 workbench CSS
//! offset 152195, `.monaco-progress-container.infinite .progress-bit`, and the `progress`
//! keyframes at 152491: `translate(0) scaleX(1)`, `translate(2500%) scaleX(3)` at 50%,
//! `translate(4900%) scaleX(1)`). The bit exists only while the bar is drawn, so a window
//! that shows no bar is asked for no frame.
use gpui::{
    Animation, AnimationExt, ElementId, Hsla, InteractiveElement, IntoElement, Styled, div,
    relative,
};
use std::time::Duration;

/// `animation-duration: 4s`.
pub const PERIOD: Duration = Duration::from_secs(4);

/// `.progress-bit { width: 2% }`.
const BIT: f32 = 0.02;

/// Where the bit is at `t` (0 to 1) of the period: its left edge and its width, as fractions
/// of the track. `scaleX` grows the bit about its centre (`transform-origin` is the centre).
pub fn bit_at(t: f32) -> (f32, f32) {
    let (shift, scale) = if t < 0.5 {
        let k = t / 0.5;
        (25. * k, 1. + 2. * k)
    } else {
        let k = (t - 0.5) / 0.5;
        (25. + 24. * k, 3. - 2. * k)
    };
    let centre = BIT * shift + BIT / 2.;
    (centre - scale * BIT / 2., scale * BIT)
}

/// The running bit in `color`, to put in an `absolute`, `overflow_hidden` track as tall as the
/// bar (`selector` names it for tests).
pub fn infinite_bit(
    id: impl Into<ElementId>,
    color: Hsla,
    selector: &'static str,
) -> impl IntoElement {
    div()
        .absolute()
        .top_0()
        .h_full()
        .bg(color)
        .debug_selector(move || selector.into())
        .with_animation(id, Animation::new(PERIOD).repeat(), |bit, t| {
            let (left, width) = bit_at(t);
            bit.left(relative(left)).w(relative(width))
        })
}

#[cfg(test)]
mod tests {
    use super::bit_at;

    fn close(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 1e-5 && (a.1 - b.1).abs() < 1e-5
    }

    #[test]
    fn the_bit_follows_the_bundle_keyframes() {
        // 0%: at the left, 2% wide.
        assert!(close(bit_at(0.), (0., 0.02)), "{:?}", bit_at(0.));
        // 50%: moved 25 widths, 3 times as wide about its centre (0.51).
        assert!(close(bit_at(0.5), (0.48, 0.06)), "{:?}", bit_at(0.5));
        // 100%: moved 49 widths, at the right edge.
        assert!(close(bit_at(1.), (0.98, 0.02)), "{:?}", bit_at(1.));
        // 25%: moved 12.5 widths, twice as wide about its centre (0.26).
        assert!(close(bit_at(0.25), (0.24, 0.04)), "{:?}", bit_at(0.25));
    }
}
