//! [`MacPage`]: a `WKWebView` in the window's view.
use crate::{Edit, File, Options, PageEvent, script};
use block2::DynBlock;
use futures::channel::mpsc::UnboundedSender;
use gpui::{Bounds, Pixels, Window};
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject, Sel},
    sel,
};
use objc2_app_kit::NSView;
use objc2_core_graphics::CGMutablePath;
use objc2_foundation::{
    NSData, NSDictionary, NSHTTPURLResponse, NSNumber, NSPoint, NSRect, NSSize, NSString, NSURL,
    NSURLRequest, ns_string,
};
use objc2_quartz_core::{CAShapeLayer, kCAFillRuleEvenOdd};
use objc2_web_kit::{
    WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate, WKNavigationType,
    WKScriptMessage, WKScriptMessageHandler, WKUIDelegate, WKURLSchemeHandler, WKURLSchemeTask,
    WKUserContentController, WKUserScript, WKUserScriptInjectionTime, WKWebView,
    WKWebViewConfiguration, WKWebsiteDataStore, WKWindowFeatures,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

type SchemeTask = ProtocolObject<dyn WKURLSchemeTask>;

/// The files the page waits for: a task may be answered only until the page stops it.
#[derive(Default)]
struct Tasks {
    last: Cell<u64>,
    open: RefCell<Vec<(u64, Retained<SchemeTask>)>>,
}

struct Ears {
    events: UnboundedSender<PageEvent>,
    tasks: Rc<Tasks>,
    /// The start of every address of the page.
    home: String,
}

impl Ears {
    fn tell(&self, event: PageEvent) {
        let _ = self.events.unbounded_send(event);
    }
}

define_class!(
    /// Hears everything the web view has to say.
    // SAFETY: `NSObject` has no requirements for its subclasses, and there is no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ears]
    #[name = "NVPageEars"]
    struct PageEars;

    // SAFETY: nothing of it is changed.
    unsafe impl NSObjectProtocol for PageEars {}

    // SAFETY: the signatures are those of the protocols.
    unsafe impl WKScriptMessageHandler for PageEars {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn message(&self, _: &WKUserContentController, message: &WKScriptMessage) {
            // SAFETY: plain getters, on the main thread.
            let (main, body) = unsafe { (message.frameInfo().isMainFrame(), message.body()) };
            // A frame in the page is not the page.
            let Some(text) = body.downcast_ref::<NSString>().filter(|_| main) else {
                return;
            };
            match serde_json::from_str::<(String, String)>(&text.to_string()) {
                Ok((kind, value)) if kind == "message" => {
                    self.ivars().tell(PageEvent::Message(value));
                }
                Ok((kind, _)) if kind == "loaded" => self.ivars().tell(PageEvent::Loaded),
                Ok((kind, value)) if kind == "state" => self.ivars().tell(PageEvent::State(value)),
                _ => {}
            }
        }
    }

    // SAFETY: as above.
    unsafe impl WKURLSchemeHandler for PageEars {
        #[unsafe(method(webView:startURLSchemeTask:))]
        fn start(&self, _: &WKWebView, task: &SchemeTask) {
            let ears = self.ivars();
            let id = ears.tasks.last.get() + 1;
            ears.tasks.last.set(id);
            // SAFETY: a plain getter, on the main thread.
            let address = unsafe { task.request() }
                .URL()
                .and_then(|u| u.absoluteString());
            let address = address.map(|a| a.to_string()).unwrap_or_default();
            let path = address.strip_prefix(&ears.home).unwrap_or_default();
            let path = path.split(['?', '#']).next().unwrap_or_default();
            let task = objc2::Message::retain(task);
            ears.tasks.open.borrow_mut().push((id, task));
            ears.tell(PageEvent::Asked(id, path.to_string()));
        }

        #[unsafe(method(webView:stopURLSchemeTask:))]
        fn stop(&self, _: &WKWebView, task: &SchemeTask) {
            let mut open = self.ivars().tasks.open.borrow_mut();
            open.retain(|(_, t)| !std::ptr::eq(&**t, task));
        }
    }

    // SAFETY: as above.
    unsafe impl WKNavigationDelegate for PageEars {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide(
            &self,
            _: &WKWebView,
            action: &WKNavigationAction,
            decide: &DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let (address, main, kind) = parts(action);
            // What a frame may show is the page's own policy; the page itself stays where it is.
            let inside = address.strip_prefix(&self.ivars().home);
            let stays = !main || inside.is_some_and(|a| a == "/" || a.starts_with("/#"));
            if !stays && kind == WKNavigationType::LinkActivated {
                self.ivars().tell(PageEvent::Link(address));
            }
            decide.call((if stays {
                WKNavigationActionPolicy::Allow
            } else {
                WKNavigationActionPolicy::Cancel
            },));
        }
    }

    // SAFETY: as above.
    unsafe impl WKUIDelegate for PageEars {
        #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn another(
            &self,
            _: &WKWebView,
            _: &WKWebViewConfiguration,
            action: &WKNavigationAction,
            _: &WKWindowFeatures,
        ) -> Option<Retained<WKWebView>> {
            let (address, _, kind) = parts(action);
            if kind == WKNavigationType::LinkActivated {
                self.ivars().tell(PageEvent::Link(address));
            }
            None
        }
    }
);

/// The address an action goes to, whether it is the page's own, and what caused it.
fn parts(action: &WKNavigationAction) -> (String, bool, WKNavigationType) {
    // SAFETY: plain getters, on the main thread.
    unsafe {
        let address = action.request().URL().and_then(|u| u.absoluteString());
        let address = address.map(|a| a.to_string()).unwrap_or_default();
        let main = action.targetFrame().is_some_and(|f| f.isMainFrame());
        (address, main, action.navigationType())
    }
}

struct ViewState {
    events: UnboundedSender<PageEvent>,
    /// What is drawn over the page, in the window's view.
    covers: RefCell<Vec<NSRect>>,
}

define_class!(
    /// The web view, which also says when it gets the keyboard.
    // SAFETY: `WKWebView` may be subclassed, and there is no `Drop`.
    #[unsafe(super(WKWebView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ViewState]
    #[name = "NVPageView"]
    struct PageView;

    impl PageView {
        #[unsafe(method(becomeFirstResponder))]
        fn become_first_responder(&self) -> bool {
            let _ = self.ivars().events.unbounded_send(PageEvent::Focused);
            // SAFETY: the superclass's method, with its signature.
            unsafe { msg_send![super(self), becomeFirstResponder] }
        }

        /// What covers the page gets the mouse there.
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> *mut NSView {
            let inside = |r: &NSRect| {
                let (x, y) = (point.x - r.origin.x, point.y - r.origin.y);
                x >= 0. && y >= 0. && x < r.size.width && y < r.size.height
            };
            if self.ivars().covers.borrow().iter().any(inside) {
                return std::ptr::null_mut();
            }
            // SAFETY: the superclass's method, with its signature.
            unsafe { msg_send![super(self), hitTest: point] }
        }
    }
);

pub(crate) struct MacPage {
    view: Retained<PageView>,
    parent: Retained<NSView>,
    content: Retained<WKUserContentController>,
    tasks: Rc<Tasks>,
    home: String,
    /// The web view refers to it weakly.
    _ears: Retained<PageEars>,
}

impl MacPage {
    pub(crate) fn new(
        window: &Window,
        options: &Options,
        events: UnboundedSender<PageEvent>,
    ) -> Option<MacPage> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return None;
        };
        // SAFETY: the handle is the window's view, which is alive while the window is.
        let parent = unsafe { Retained::retain(handle.ns_view.cast::<NSView>().as_ptr()) }?;
        MacPage::in_view(parent, options, events)
    }

    pub(crate) fn in_view(
        parent: Retained<NSView>,
        options: &Options,
        events: UnboundedSender<PageEvent>,
    ) -> Option<MacPage> {
        let mtm = MainThreadMarker::new()?;
        let home = format!("{}://{}", script::SCHEME, options.host);
        let tasks = Rc::new(Tasks::default());
        let ears = PageEars::alloc(mtm).set_ivars(Ears {
            events: events.clone(),
            tasks: tasks.clone(),
            home: home.clone(),
        });
        // SAFETY: `NSObject`'s initializer.
        let ears: Retained<PageEars> = unsafe { msg_send![super(ears), init] };
        // SAFETY: all of it on the main thread, with objects made here.
        let (view, content) = unsafe {
            let content = WKUserContentController::new(mtm);
            let name = NSString::from_str(script::HANDLER);
            content.addScriptMessageHandler_name(ProtocolObject::from_ref(&*ears), &name);
            let source = NSString::from_str(&script::start(&options.before));
            let first = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                WKUserScript::alloc(mtm),
                &source,
                WKUserScriptInjectionTime::AtDocumentStart,
                true,
            );
            content.addUserScript(&first);
            let config = WKWebViewConfiguration::new(mtm);
            config.setUserContentController(&content);
            // Nothing of a page outlives it, and no page sees another's.
            config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
            config.setURLSchemeHandler_forURLScheme(
                Some(ProtocolObject::from_ref(&*ears)),
                &NSString::from_str(script::SCHEME),
            );
            let preferences = config.defaultWebpagePreferences();
            preferences.setAllowsContentJavaScript(options.scripts);
            let view = PageView::alloc(mtm).set_ivars(ViewState {
                events,
                covers: RefCell::default(),
            });
            let zero = NSRect::new(NSPoint::new(0., 0.), NSSize::new(0., 0.));
            let view: Retained<PageView> =
                msg_send![super(view), initWithFrame: zero, configuration: &*config];
            view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*ears)));
            view.setUIDelegate(Some(ProtocolObject::from_ref(&*ears)));
            // The window shows through until the page draws its own background.
            let no: Retained<NSNumber> = NSNumber::new_bool(false);
            let _: () = msg_send![&*view, setValue: &*no, forKey: ns_string!("drawsBackground")];
            (view, content)
        };
        view.setHidden(true);
        parent.addSubview(&view);
        Some(MacPage {
            view,
            parent,
            content,
            tasks,
            home,
            _ears: ears,
        })
    }

    pub(crate) fn load(&self) {
        let address = NSString::from_str(&format!("{}/", self.home));
        if let Some(url) = NSURL::URLWithString(&address) {
            // SAFETY: on the main thread, as the whole type is.
            unsafe { self.view.loadRequest(&NSURLRequest::requestWithURL(&url)) };
        }
    }

    pub(crate) fn run(&self, script: &str) {
        // SAFETY: on the main thread; nobody waits for the result.
        unsafe {
            (self.view).evaluateJavaScript_completionHandler(&NSString::from_str(script), None);
        }
    }

    pub(crate) fn answer(&self, id: u64, file: Option<File>) {
        let task = {
            let mut open = self.tasks.open.borrow_mut();
            let Some(at) = open.iter().position(|(i, _)| *i == id) else {
                // The page no longer wants it.
                return;
            };
            open.remove(at).1
        };
        // SAFETY: the task was not stopped, and gets each part once, in this order.
        unsafe {
            let Some(url) = task.request().URL() else {
                return;
            };
            let (status, (bytes, kind)) = match file {
                Some(file) => (200, file),
                None => (404, Default::default()),
            };
            let names = [
                ns_string!("Content-Type"),
                ns_string!("Access-Control-Allow-Origin"),
                ns_string!("Cache-Control"),
                ns_string!("X-Content-Type-Options"),
            ];
            let values = [
                NSString::from_str(&kind),
                NSString::from_str(&self.home),
                NSString::from_str("no-cache"),
                NSString::from_str("nosniff"),
            ];
            let headers = NSDictionary::from_retained_objects(&names, &values);
            let response = NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(
                NSHTTPURLResponse::alloc(),
                &url,
                status,
                Some(ns_string!("HTTP/1.1")),
                Some(&headers),
            );
            let Some(response) = response else { return };
            task.didReceiveResponse(&response);
            task.didReceiveData(&NSData::with_bytes(&bytes));
            task.didFinish();
        }
    }

    /// Bounds in the window as a rectangle in its view.
    fn rect(&self, bounds: Bounds<Pixels>) -> NSRect {
        let px = |p: Pixels| f64::from(f32::from(p));
        let (w, h) = (px(bounds.size.width), px(bounds.size.height));
        let mut y = px(bounds.origin.y);
        if !self.parent.isFlipped() {
            y = self.parent.bounds().size.height - y - h;
        }
        NSRect::new(NSPoint::new(px(bounds.origin.x), y), NSSize::new(w, h))
    }

    /// Puts the page at `bounds`, with holes where `covers` are drawn: the page is above all
    /// the window draws itself.
    pub(crate) fn place(&self, bounds: Bounds<Pixels>, covers: &[Bounds<Pixels>]) {
        let frame = self.rect(bounds);
        let holes: Vec<NSRect> = covers
            .iter()
            .filter(|c| c.intersects(&bounds))
            .map(|c| self.rect(*c))
            .collect();
        if self.view.frame() == frame && *self.view.ivars().covers.borrow() == holes {
            return;
        }
        self.view.setFrame(frame);
        self.cut(&holes);
        self.view.ivars().covers.replace(holes);
    }

    /// Cuts `holes`, rectangles in the window's view, out of what the page shows.
    fn cut(&self, holes: &[NSRect]) {
        self.view.setWantsLayer(true);
        let Some(layer) = self.view.layer() else {
            return;
        };
        if holes.is_empty() {
            // SAFETY: a layer without a mask shows all of itself.
            unsafe { layer.setMask(None) };
            return;
        }
        let whole = layer.bounds();
        let size = self.view.bounds().size;
        let path = CGMutablePath::new();
        // SAFETY: the path is valid, and no transform is given.
        unsafe { CGMutablePath::add_rect(Some(&path), std::ptr::null(), whole) };
        for hole in holes {
            let mut hole = self.view.convertRect_fromView(*hole, Some(&self.parent));
            // A layer's coordinates may run the other way than its view's.
            if layer.contentsAreFlipped() != self.view.isFlipped() {
                hole.origin.y = size.height - hole.origin.y - hole.size.height;
            }
            // SAFETY: as above.
            unsafe { CGMutablePath::add_rect(Some(&path), std::ptr::null(), hole) };
        }
        let mask = CAShapeLayer::new();
        mask.setFrame(whole);
        mask.setPath(Some(&path));
        // SAFETY: the rule is one of the two there are, and the mask is in no other layer.
        unsafe {
            mask.setFillRule(kCAFillRuleEvenOdd);
            layer.setMask(Some(&mask));
        }
    }

    pub(crate) fn show(&self, shown: bool) {
        if self.view.isHidden() == shown {
            self.view.setHidden(!shown);
        }
    }

    pub(crate) fn focus(&self, focused: bool) {
        let Some(window) = self.parent.window() else {
            return;
        };
        let has = self.has_keyboard();
        if focused && !has {
            window.makeFirstResponder(Some(&self.view));
        } else if !focused && has {
            window.makeFirstResponder(Some(&self.parent));
        }
    }

    /// Whether the web view, or something inside it, gets the keys.
    fn has_keyboard(&self) -> bool {
        let first = self.parent.window().and_then(|w| w.firstResponder());
        let first = first.and_then(|r| r.downcast::<NSView>().ok());
        first.is_some_and(|v| v.isDescendantOf(&self.view))
    }

    pub(crate) fn edit(&self, edit: Edit) {
        let action: Sel = match edit {
            Edit::Undo => sel!(undo:),
            Edit::Redo => sel!(redo:),
            Edit::Cut => sel!(cut:),
            Edit::Copy => sel!(copy:),
            Edit::Paste => sel!(paste:),
            Edit::SelectAll => sel!(selectAll:),
        };
        let none: Option<&AnyObject> = None;
        // SAFETY: these are actions of a responder: one argument, no result, and the web view
        // passes on the ones it does not know.
        let _: bool = unsafe { msg_send![&*self.view, tryToPerform: action, with: none] };
    }
}

impl Drop for MacPage {
    fn drop(&mut self) {
        // SAFETY: on the main thread, as the whole type is.
        unsafe {
            self.focus(false);
            self.content.removeAllScriptMessageHandlers();
            self.view.stopLoading();
            self.view.setNavigationDelegate(None);
            self.view.setUIDelegate(None);
        }
        self.view.removeFromSuperview();
    }
}
