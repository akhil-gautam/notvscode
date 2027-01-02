//! A real page in a window that is never shown: its API, its files, its links.
#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    mac::main();
}

#[cfg(target_os = "macos")]
mod mac {
    use futures::channel::mpsc::UnboundedReceiver;
    use gpui::{Bounds, point, px, size};
    use nv_webview::{Options, Page, PageEvent, SCHEME, state_script, theme_script};
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSWindow,
        NSWindowStyleMask,
    };
    use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSPoint, NSRect, NSRunLoop, NSSize};
    use std::{
        ptr::NonNull,
        time::{Duration, Instant},
    };

    const HTML: &str = r#"<!DOCTYPE html><html><head>
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src nv-page:; style-src nv-page:; connect-src nv-page:;">
<link rel="stylesheet" href="nv-page://p1/@file/a%20b/look.css">
<script src="nv-page://p1/@file/main.js"></script></head><body></body></html>"#;

    const MAIN: &str = r#"
const api = acquireVsCodeApi();
let twice; try { acquireVsCodeApi(); } catch (e) { twice = String(e.message); }
window.addEventListener('message', (e) => api.postMessage({ heard: e.data }));
window.addEventListener('load', async () => {
  const style = getComputedStyle(document.body);
  let other; try { other = (await fetch('nv-page://p1/@file/none')).status; } catch (e) { other = 'failed'; }
  api.postMessage({ kept: api.getState(), twice, other, padding: style.paddingLeft, color: style.color,
    kind: document.body.dataset.vscodeThemeKind, font: style.fontFamily });
  api.setState({ n: 2 });
});
"#;

    /// Runs the page, answers its files, until it has told `n` messages.
    fn until(page: &Page, events: &mut UnboundedReceiver<PageEvent>, n: usize) -> Vec<String> {
        let mut told = Vec::new();
        let limit = Instant::now() + Duration::from_secs(20);
        while told.len() < n {
            assert!(Instant::now() < limit, "timed out after {told:?}");
            // SAFETY: a constant of the framework.
            let mode = unsafe { NSDefaultRunLoopMode };
            let soon = NSDate::dateWithTimeIntervalSinceNow(0.01);
            NSRunLoop::currentRunLoop().runMode_beforeDate(mode, &soon);
            while let Ok(event) = events.try_recv() {
                match event {
                    PageEvent::Asked(id, path) => {
                        let file = |text: &str, kind: &str| Some((text.into(), kind.to_string()));
                        page.answer(
                            id,
                            match &*path {
                                "/" => file(HTML, "text/html; charset=utf-8"),
                                "/@file/main.js" => file(MAIN, "text/javascript"),
                                "/@file/a%20b/look.css" => {
                                    file("body { padding-left: 7px }", "text/css")
                                }
                                _ => None,
                            },
                        );
                    }
                    PageEvent::Message(m) => told.push(m),
                    PageEvent::State(s) => told.push(format!("state {s}")),
                    PageEvent::Loaded => told.push("loaded".to_string()),
                    PageEvent::Link(to) => told.push(format!("link {to}")),
                    PageEvent::Focused => {}
                }
            }
        }
        told
    }

    pub fn main() {
        assert_eq!(SCHEME, "nv-page");
        let mtm = MainThreadMarker::new().expect("the main thread");
        // It shows nothing: no Dock icon, and the window is never ordered in.
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(400., 300.));
        // SAFETY: a plain window, which the test keeps.
        let window = unsafe {
            let w = NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame,
                NSWindowStyleMask::Titled,
                NSBackingStoreType::Buffered,
                true,
            );
            w.setReleasedWhenClosed(false);
            w
        };
        let view = window.contentView().expect("a view");
        let colors = [("--vscode-editor-foreground", "rgb(1, 2, 3)")];
        let colors = colors.map(|(a, b)| (a.to_string(), b.to_string()));
        let theme = theme_script("Dark", false, false, colors, true);
        let options = Options {
            host: "p1".into(),
            scripts: true,
            before: format!("{theme}\n{}", state_script(r#"{"n":1}"#)),
        };
        // SAFETY: it is a view.
        let made = unsafe { Page::in_native_view(NonNull::from(&*view).cast(), &options) };
        let (page, mut events) = made.expect("a page");
        let at = Bounds::new(point(px(10.), px(20.)), size(px(200.), px(100.)));
        page.place(at, &[]);
        page.show(true);
        page.load();
        let told = until(&page, &mut events, 3);
        assert!(told.contains(&"loaded".to_string()), "{told:?}");
        assert!(told.contains(&"state {\"n\":2}".to_string()), "{told:?}");
        let first = told.iter().find(|t| t.contains("kept")).expect("a message");
        let first: serde_json::Value = serde_json::from_str(first).unwrap();
        assert_eq!(first["kept"]["n"], 1);
        assert_eq!(first["other"], 404);
        assert!(
            first["twice"]
                .as_str()
                .unwrap()
                .contains("already been acquired")
        );
        assert_eq!(first["padding"], "7px", "the page's own looks win");
        assert_eq!(first["color"], "rgb(1, 2, 3)");
        assert_eq!(first["kind"], "vscode-dark");

        page.post(r#"{"a":"</script>\u2028"}"#);
        let told = until(&page, &mut events, 1);
        assert_eq!(told, ["{\"heard\":{\"a\":\"</script>\u{2028}\"}}"]);

        // Something over the page: it shows through and gets the mouse.
        page.place(
            at,
            &[Bounds::new(point(px(20.), px(30.)), size(px(50.), px(10.)))],
        );
        let web = view.subviews().firstObject().expect("the web view");
        let hit = |x: f64, y: f64| {
            let y = if view.isFlipped() { y } else { 300. - y };
            web.hitTest(NSPoint::new(x, y)).is_some()
        };
        assert!(!hit(25., 35.) && hit(15., 35.) && hit(25., 45.) && !hit(5., 35.));

        drop(page);
        assert_eq!(view.subviews().count(), 0);
        println!("page: all passed");
    }
}
