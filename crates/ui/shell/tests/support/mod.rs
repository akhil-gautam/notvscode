//! Shared harness for the shell's file tests: a workbench window with a temp directory.
#![allow(dead_code)] // each test binary uses a different subset

use gpui::{AnyWindowHandle, TestAppContext, WindowHandle};
use nv_keymap::ContextKeys;
use nv_shell::Workbench;
use std::path::{Path, PathBuf};

pub struct Harness {
    pub window: WindowHandle<Workbench>,
    pub any: AnyWindowHandle,
    _dir: tempfile::TempDir,
    pub dir: PathBuf,
}

pub fn setup(cx: &mut TestAppContext) -> Harness {
    cx.update(nv_shell::init);
    let window = cx.add_window(Workbench::new);
    // The test platform does not activate new windows; focus events need an active one.
    window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    Harness {
        window,
        any: window.into(),
        _dir: dir,
        dir: path,
    }
}

impl Harness {
    pub fn file(&self, name: &str, text: &str) -> PathBuf {
        let p = self.dir.join(name);
        std::fs::write(&p, text).unwrap();
        p
    }

    pub fn open(&self, cx: &mut TestAppContext, path: &Path) {
        let path = path.to_path_buf();
        self.window
            .update(cx, |wb, window, cx| wb.open_path(path, window, cx))
            .unwrap();
        cx.run_until_parked();
    }

    pub fn text(&self, cx: &mut TestAppContext) -> String {
        self.window
            .update(cx, |wb, _, cx| {
                wb.active_view()
                    .map(|v| v.read(cx).editor().text())
                    .unwrap_or_default()
            })
            .unwrap()
    }

    pub fn title(&self, cx: &mut TestAppContext) -> String {
        self.window.update(cx, |wb, _, _| wb.title.clone()).unwrap()
    }

    /// The window's edited dot (some document is dirty).
    pub fn edited(&self, cx: &mut TestAppContext) -> bool {
        self.window.update(cx, |wb, _, _| wb.edited).unwrap()
    }

    pub fn status(&self, cx: &mut TestAppContext) -> Vec<String> {
        self.window
            .update(cx, |wb, _, cx| wb.status_items(cx))
            .unwrap()
    }

    /// The context keys a keystroke in this window would see.
    pub fn context(&self, cx: &mut TestAppContext) -> ContextKeys {
        self.window.update(cx, |wb, _, cx| wb.context(cx)).unwrap()
    }

    pub fn context_true(&self, cx: &mut TestAppContext, key: &str) -> bool {
        self.context(cx).is_true(key)
    }

    pub fn tabs(&self, cx: &mut TestAppContext) -> usize {
        self.window
            .update(cx, |wb, _, _| wb.documents.len())
            .unwrap()
    }
}

impl Harness {
    /// Where the element tagged `debug_selector(selector)` was drawn in the last frame.
    pub fn bounds(
        &self,
        cx: &mut TestAppContext,
        selector: &'static str,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        let mut vcx = gpui::VisualTestContext::from_window(self.any, cx);
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        vcx.debug_bounds(selector)
    }

    /// A left click in the middle of the element tagged `selector`.
    pub fn click(&self, cx: &mut TestAppContext, selector: &'static str) {
        let bounds = self
            .bounds(cx, selector)
            .unwrap_or_else(|| panic!("{selector} was not drawn"));
        let mut vcx = gpui::VisualTestContext::from_window(self.any, cx);
        vcx.simulate_click(bounds.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    }
}
