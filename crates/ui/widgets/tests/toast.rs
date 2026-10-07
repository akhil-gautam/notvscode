//! The notification row widget (P7B-T10).
use gpui::{
    Context, Hsla, Modifiers, Pixels, Render, TestAppContext, VisualTestContext, Window, div,
    point, prelude::*, px, rgb,
};
use nv_widgets::toast::{
    ToastColors, ToastHandlers, ToastProgress, ToastProps, ToastRow, ToastSegment, ToastSeverity,
    clamp_width,
};
use std::{cell::RefCell, rc::Rc};

#[derive(Default)]
struct Log {
    toggles: u32,
    closes: u32,
    links: Vec<String>,
    actions: Vec<usize>,
    mores: u32,
}

struct Host {
    props: Box<dyn Fn() -> ToastProps>,
    log: Rc<RefCell<Log>>,
}

fn colors() -> ToastColors {
    let c = |v| Hsla::from(rgb(v));
    ToastColors {
        background: c(0x202020),
        foreground: c(0xcccccc),
        border: Hsla::transparent_black(),
        link: c(0x4daafc),
        description: c(0x9d9d9d),
        error: c(0xf85149),
        warning: c(0xcca700),
        info: c(0x3794ff),
        button_background: c(0x0078d4),
        button_foreground: c(0xffffff),
        progress_bar: c(0x0e70c0),
    }
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let log = self.log.clone();
        let handlers = ToastHandlers {
            on_toggle: Box::new({
                let l = log.clone();
                move |_, _| l.borrow_mut().toggles += 1
            }),
            on_close: Box::new({
                let l = log.clone();
                move |_, _| l.borrow_mut().closes += 1
            }),
            on_link: Box::new({
                let l = log.clone();
                move |t, _, _| l.borrow_mut().links.push(t.to_string())
            }),
            on_action: Box::new({
                let l = log.clone();
                move |i, _, _| l.borrow_mut().actions.push(i)
            }),
            on_more: Box::new({
                let l = log.clone();
                move |_, _| l.borrow_mut().mores += 1
            }),
        };
        div()
            .size_full()
            .child(ToastRow::new((self.props)(), handlers, colors()))
    }
}

fn props(text: &str) -> ToastProps {
    ToastProps {
        severity: ToastSeverity::Info,
        segments: vec![ToastSegment::Text(text.to_string())],
        source: None,
        expanded: false,
        can_collapse: true,
        primary: vec![],
        has_secondary: false,
        progress: None,
        width: 450.,
    }
}

fn setup(
    cx: &mut TestAppContext,
    props: impl Fn() -> ToastProps + 'static,
) -> (VisualTestContext, Rc<RefCell<Log>>) {
    let log = Rc::new(RefCell::new(Log::default()));
    let l = log.clone();
    let window = cx.add_window(move |_, _| Host {
        props: Box::new(props),
        log: l,
    });
    let vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();
    (vcx, log)
}

fn click(vcx: &mut VisualTestContext, at: gpui::Point<Pixels>) {
    vcx.simulate_event(gpui::MouseDownEvent {
        position: at,
        modifiers: Modifiers::none(),
        button: gpui::MouseButton::Left,
        click_count: 1,
        first_mouse: false,
    });
    vcx.simulate_event(gpui::MouseUpEvent {
        position: at,
        modifiers: Modifiers::none(),
        button: gpui::MouseButton::Left,
        click_count: 1,
    });
    vcx.run_until_parked();
}

fn centre(vcx: &mut VisualTestContext, selector: &'static str) -> gpui::Point<Pixels> {
    vcx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
        .center()
}

#[gpui::test]
fn renders_the_message_the_close_button_and_the_severity_icon(cx: &mut TestAppContext) {
    let (mut vcx, log) = setup(cx, || props("Hello there"));
    assert!(vcx.debug_bounds("toast-message").is_some());
    assert!(vcx.debug_bounds("toast-severity").is_some());
    // A collapsed row lays its toolbar over the end of the line (shown on hover only).
    let row = vcx.debug_bounds("toast").unwrap();
    let close = vcx.debug_bounds("toast-close").unwrap();
    assert!(close.right() <= row.right() && close.left() > row.center().x);
    let inside = vcx.debug_bounds("toast").unwrap().center();
    vcx.simulate_mouse_move(inside, None, Modifiers::none());
    vcx.run_until_parked();
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    assert!(
        vcx.debug_bounds("toast-close").is_some(),
        "close shows on hover"
    );
    assert!(vcx.debug_bounds("toast-toggle").is_some(), "so does expand");
    let at = centre(&mut vcx, "toast-close");
    click(&mut vcx, at);
    assert_eq!(log.borrow().closes, 1);
    let at = centre(&mut vcx, "toast-toggle");
    click(&mut vcx, at);
    assert_eq!(log.borrow().toggles, 1);
}

#[gpui::test]
fn the_toggle_is_absent_when_the_row_cannot_collapse(cx: &mut TestAppContext) {
    let (mut vcx, _) = setup(cx, || ToastProps {
        can_collapse: false,
        expanded: true,
        primary: vec!["Go".into()],
        ..props("with actions")
    });
    assert!(vcx.debug_bounds("toast-toggle").is_none());
    assert!(vcx.debug_bounds("toast-close").is_some());
}

#[gpui::test]
fn a_collapsed_row_is_one_line_and_an_expanded_row_shows_the_source(cx: &mut TestAppContext) {
    let long = "word ".repeat(80);
    let long2 = long.clone();
    let (collapsed, _) = {
        let (mut vcx, log) = setup(cx, move || ToastProps {
            source: Some("Git".into()),
            width: 200.,
            ..props(&long)
        });
        assert!(
            vcx.debug_bounds("toast-source").is_none(),
            "collapsed hides the source"
        );
        let h = vcx.debug_bounds("toast").unwrap().size.height;
        // One 22 px line plus the 6 px padding above and below.
        assert_eq!(h, px(34.));
        (h, log)
    };
    let (mut vcx, _) = setup(cx, move || ToastProps {
        source: Some("Git".into()),
        expanded: true,
        width: 200.,
        ..props(&long2)
    });
    assert!(
        vcx.debug_bounds("toast-source").is_some(),
        "expanded shows the source"
    );
    assert!(vcx.debug_bounds("toast").unwrap().size.height > collapsed);
}

#[gpui::test]
fn primary_actions_render_as_buttons_in_order(cx: &mut TestAppContext) {
    let (mut vcx, log) = setup(cx, || ToastProps {
        expanded: true,
        can_collapse: false,
        primary: vec!["First".into(), "Second".into()],
        has_secondary: true,
        ..props("act")
    });
    let a = vcx.debug_bounds("toast-action-0").unwrap();
    let b = vcx.debug_bounds("toast-action-1").unwrap();
    let more = vcx.debug_bounds("toast-more").unwrap();
    assert!(
        a.right() <= b.left() && b.right() <= more.left(),
        "in order"
    );
    let at = b.center();
    click(&mut vcx, at);
    let at = a.center();
    click(&mut vcx, at);
    let at = more.center();
    click(&mut vcx, at);
    assert_eq!(log.borrow().actions, [1, 0]);
    assert_eq!(log.borrow().mores, 1);
}

#[gpui::test]
fn a_link_click_calls_on_link_with_its_target(cx: &mut TestAppContext) {
    let (mut vcx, log) = setup(cx, || ToastProps {
        segments: vec![ToastSegment::Link {
            label: "the docs".into(),
            target: "https://example.com/x".into(),
        }],
        ..props("")
    });
    let b = vcx.debug_bounds("toast-message").unwrap();
    click(&mut vcx, point(b.left() + px(4.), b.center().y));
    assert_eq!(log.borrow().links, ["https://example.com/x"]);
}

#[gpui::test]
fn text_outside_a_link_does_not_call_on_link(cx: &mut TestAppContext) {
    let (mut vcx, log) = setup(cx, || ToastProps {
        segments: vec![
            ToastSegment::Text("a long piece of plain text before ".into()),
            ToastSegment::Link {
                label: "x".into(),
                target: "t".into(),
            },
        ],
        ..props("")
    });
    let b = vcx.debug_bounds("toast-message").unwrap();
    click(&mut vcx, point(b.left() + px(4.), b.center().y));
    assert!(log.borrow().links.is_empty());
}

#[gpui::test]
fn a_progress_bar_renders_for_infinite_and_total(cx: &mut TestAppContext) {
    let (mut vcx, _) = setup(cx, || ToastProps {
        progress: Some(ToastProgress::Infinite),
        ..props("busy")
    });
    assert!(vcx.debug_bounds("toast-progress").is_some());
    assert!(vcx.debug_bounds("toast-progress-bar").is_some());
    let (mut vcx, _) = setup(cx, || ToastProps {
        progress: Some(ToastProgress::Fraction(0.5)),
        ..props("half")
    });
    let track = vcx.debug_bounds("toast-progress").unwrap();
    let bar = vcx.debug_bounds("toast-progress-bar").unwrap();
    assert_eq!(track.size.height, px(2.));
    assert!((bar.size.width.as_f32() - track.size.width.as_f32() / 2.).abs() < 1.);
    let (mut vcx, _) = setup(cx, || props("none"));
    assert!(vcx.debug_bounds("toast-progress").is_none());
}

#[gpui::test]
fn width_never_exceeds_450(cx: &mut TestAppContext) {
    let (mut vcx, _) = setup(cx, || ToastProps {
        width: 900.,
        ..props("wide")
    });
    assert_eq!(vcx.debug_bounds("toast").unwrap().size.width, px(450.));
    let (mut vcx, _) = setup(cx, || ToastProps {
        width: 120.,
        ..props("narrow")
    });
    assert_eq!(vcx.debug_bounds("toast").unwrap().size.width, px(120.));
    assert_eq!(clamp_width(900.), 450.);
    assert_eq!(clamp_width(-5.), 0.);
    assert_eq!(clamp_width(f32::NAN), 0.);
}
