//! [`Page`]: a web page inside a window, for what extensions draw with HTML. On macOS it is a
//! `WKWebView` over the window's own view; the page has an address of its own, sees no other
//! page's data, and gets files only from who made it. In tests it is a record of what was asked.
#[cfg(target_os = "macos")]
mod mac;
mod script;

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gpui::{Bounds, Pixels, Window};
use std::{cell::RefCell, rc::Rc};

pub use script::{SCHEME, state_script, theme_script};

/// A file for a page: its bytes and its kind (`text/css`).
pub type File = (Vec<u8>, String);

/// What a page tells its owner.
pub enum PageEvent {
    /// A message of the page (`acquireVsCodeApi().postMessage`), as JSON.
    Message(String),
    /// What the page keeps (`setState`), as JSON.
    State(String),
    /// The user followed a link out of the page.
    Link(String),
    /// The page wants a file; the path is the one in its address, still encoded.
    Asked(u64, String),
    /// The page is there with all it asked for, and hears messages.
    Loaded,
    /// The keyboard goes to the page now.
    Focused,
}

/// What a page is made with.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// The host of its address: no two pages have the same.
    pub host: String,
    /// Whether the page's own scripts run.
    pub scripts: bool,
    /// Runs before anything of the page.
    pub before: String,
}

/// A command of the Edit menu for the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

/// What a page in a test was asked to do.
#[derive(Debug, Default)]
pub struct Record {
    pub loads: usize,
    pub scripts: Vec<String>,
    pub shown: bool,
    pub focused: bool,
    pub bounds: Option<Bounds<Pixels>>,
    pub covers: Vec<Bounds<Pixels>>,
    pub answers: Vec<(u64, Option<File>)>,
}

enum Backend {
    #[cfg(target_os = "macos")]
    Mac(mac::MacPage),
    Record(Rc<RefCell<Record>>),
}

pub struct Page {
    backend: Backend,
    events: UnboundedSender<PageEvent>,
}

impl Page {
    /// A page over `window`, hidden until [`Page::show`]; `None` where the system has none.
    pub fn new(window: &Window, options: &Options) -> Option<(Page, UnboundedReceiver<PageEvent>)> {
        #[cfg(target_os = "macos")]
        {
            let (events, rx) = unbounded();
            let page = mac::MacPage::new(window, options, events.clone())?;
            let backend = Backend::Mac(page);
            Some((Page { backend, events }, rx))
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (window, options);
            None
        }
    }

    /// A page in any native view, for the test that has a window of its own.
    ///
    /// # Safety
    /// `view` is an `NSView`.
    #[cfg(target_os = "macos")]
    #[doc(hidden)]
    pub unsafe fn in_native_view(
        view: std::ptr::NonNull<std::ffi::c_void>,
        options: &Options,
    ) -> Option<(Page, UnboundedReceiver<PageEvent>)> {
        let (events, rx) = unbounded();
        // SAFETY: the caller says so.
        let parent = unsafe { objc2::rc::Retained::retain(view.cast().as_ptr()) }?;
        let page = mac::MacPage::in_view(parent, options, events.clone())?;
        let backend = Backend::Mac(page);
        Some((Page { backend, events }, rx))
    }

    /// A page that only keeps a record.
    pub fn new_test() -> (Page, UnboundedReceiver<PageEvent>) {
        let (events, rx) = unbounded();
        let backend = Backend::Record(Rc::default());
        (Page { backend, events }, rx)
    }

    /// What a test page was asked to do.
    pub fn record(&self) -> Option<Rc<RefCell<Record>>> {
        match &self.backend {
            Backend::Record(r) => Some(r.clone()),
            #[cfg(target_os = "macos")]
            Backend::Mac(_) => None,
        }
    }

    /// As if the page had told `event`.
    pub fn simulate(&self, event: PageEvent) {
        let _ = self.events.unbounded_send(event);
    }

    /// Loads the page from its address, from the start.
    pub fn load(&self) {
        match &self.backend {
            #[cfg(target_os = "macos")]
            Backend::Mac(p) => p.load(),
            Backend::Record(r) => r.borrow_mut().loads += 1,
        }
    }

    /// Runs a script in the page.
    pub fn run(&self, script: &str) {
        match &self.backend {
            #[cfg(target_os = "macos")]
            Backend::Mac(p) => p.run(script),
            Backend::Record(r) => r.borrow_mut().scripts.push(script.to_string()),
        }
    }

    /// Gives the page a message, as JSON.
    pub fn post(&self, message: &str) {
        self.run(&script::post(message));
    }

    /// Answers [`PageEvent::Asked`]: `None` when there is no such file.
    pub fn answer(&self, id: u64, file: Option<File>) {
        match &self.backend {
            #[cfg(target_os = "macos")]
            Backend::Mac(p) => p.answer(id, file),
            Backend::Record(r) => r.borrow_mut().answers.push((id, file)),
        }
    }

    /// Puts the page at `bounds` of the window. Where something else is drawn over it,
    /// `covers`, the page lets it through.
    pub fn place(&self, bounds: Bounds<Pixels>, covers: &[Bounds<Pixels>]) {
        match &self.backend {
            #[cfg(target_os = "macos")]
            Backend::Mac(p) => p.place(bounds, covers),
            Backend::Record(r) => {
                let mut r = r.borrow_mut();
                r.bounds = Some(bounds);
                r.covers = covers.to_vec();
            }
        }
    }

    pub fn show(&self, shown: bool) {
        match &self.backend {
            #[cfg(target_os = "macos")]
            Backend::Mac(p) => p.show(shown),
            Backend::Record(r) => r.borrow_mut().shown = shown,
        }
    }

    /// Gives the keyboard to the page, or back to the window if the page has it.
    pub fn focus(&self, focused: bool) {
        match &self.backend {
            #[cfg(target_os = "macos")]
            Backend::Mac(p) => p.focus(focused),
            Backend::Record(r) => r.borrow_mut().focused = focused,
        }
    }

    pub fn edit(&self, edit: Edit) {
        match &self.backend {
            #[cfg(target_os = "macos")]
            Backend::Mac(p) => p.edit(edit),
            Backend::Record(r) => r.borrow_mut().scripts.push(format!("{edit:?}")),
        }
    }
}
