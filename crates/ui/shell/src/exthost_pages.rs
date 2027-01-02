//! Web pages of extensions: in a tab of their own (`window.createWebviewPanel`) or as a view of
//! the side bar. A page is the system's web view over the window ([`nv_webview`]), so each frame
//! says where it goes, whether it is seen at all, and what is drawn over it.
//!
//! A page gets no more than its extension gave it: files only from the folders the extension
//! names, an address of its own, and links only through the app.
use crate::{
    documents::{DocId, PaneDoc, PaneKind, update_workbench},
    extension_points::Picture,
    globals::ThemeExt,
    workbench::Workbench,
};
use futures::StreamExt;
use gpui::{
    AnyElement, App, Bounds, Context, FocusHandle, Global, KeyDownEvent, Pixels, Task, Window,
    canvas, div, prelude::*,
};
use nv_exthost::{Arg, Reply, Responder, dto};
use nv_theme::{ColorRegistry, Theme, ThemeKind};
use nv_webview::{Edit, File, Options, Page, PageEvent, Record, SCHEME};
use nv_workspace::OpenMode;
use serde_json::{Map, Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

/// A file of a page can be this big.
const BIGGEST: u64 = 200 * 1024 * 1024;
/// Where a page's files are in its address.
const FILES: &str = "/@file";

/// Real pages; without it (tests) a page only keeps a record.
struct RealPages;
impl Global for RealPages {}

pub fn enable_pages(cx: &mut App) {
    cx.set_global(RealPages);
}

/// Where a page is.
enum Place {
    Tab(DocId),
    View(&'static str),
}

struct WebPage {
    place: Place,
    /// Made with the first content, and again when its options change what may run.
    page: Option<Rc<Page>>,
    _events: Option<Task<()>>,
    focus: FocusHandle,
    /// Where this frame draws it.
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    html: String,
    scripts: bool,
    /// The folders it may have files from.
    roots: Vec<PathBuf>,
    /// The commands its links may run: none, all (`true`) or these.
    commands: Value,
    /// Messages it gets once it is there.
    waiting: Vec<String>,
    loaded: bool,
    /// What it kept, as JSON.
    state: Option<String>,
    /// Its tab's.
    icon: Option<Picture>,
    /// What the host knows: active, visible, the group.
    told: (bool, bool, usize),
    /// Whether the page or the window was given the keyboard last.
    focused: bool,
    host: String,
}

#[derive(Default)]
pub(crate) struct Pages {
    all: HashMap<String, WebPage>,
    made: u64,
    /// Which host made them.
    run: u64,
    /// Views an extension draws, by their id, and the page of each that was asked for.
    providers: BTreeSet<String>,
    views: HashMap<&'static str, String>,
    /// What the page of a view kept, for the next one.
    kept: HashMap<&'static str, String>,
    shown: BTreeSet<&'static str>,
    /// The theme the pages have.
    theme: Option<Arc<Theme>>,
    /// What this frame draws over the tabs.
    covers: Rc<RefCell<Vec<Bounds<Pixels>>>>,
}

/// The addresses an extension writes (`asWebviewUri`, `cspSource`) as the page's own.
fn ours(text: &str, host: &str) -> String {
    let files = format!("{SCHEME}://{host}{FILES}");
    text.replace("https://file%2B.vscode-resource.vscode-cdn.net", &files)
        .replace("https://file+.vscode-resource.vscode-cdn.net", &files)
        .replace("https://*.vscode-cdn.net", &format!("{SCHEME}:"))
}

fn kind_of(path: &Path) -> &'static str {
    let ending = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    match ending.to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" | "cjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "txt" | "md" => "text/plain; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        "pdf" => "application/pdf",
        "mp3" => "audio/mpeg",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    }
}

/// The file at `path`, when it really is in one of `roots`.
fn read(path: &Path, roots: &[PathBuf]) -> Option<File> {
    let real = path.canonicalize().ok()?;
    let inside = |root: &PathBuf| root.canonicalize().is_ok_and(|r| real.starts_with(r));
    if !roots.iter().any(inside) {
        tracing::warn!(path = %path.display(), "a page asked for a file outside its folders");
        return None;
    }
    let about = std::fs::metadata(&real).ok()?;
    if !about.is_file() || about.len() > BIGGEST {
        return None;
    }
    Some((std::fs::read(&real).ok()?, kind_of(path).to_string()))
}

/// The CSS variable of a colour.
fn variable(id: &str) -> String {
    format!("--vscode-{}", id.replace('.', "-"))
}

/// The theme and the fonts as the CSS variables of VS Code's pages.
fn theme_of(
    theme: &Theme,
    code: (&str, f32),
    more: impl Iterator<Item = (String, String)>,
    start: bool,
) -> String {
    let colors = ColorRegistry::builtin().ids().filter_map(|id| {
        let color = theme.color(id)?.to_hex();
        Some((variable(id), color))
    });
    let font = |name: &str, value: String| (format!("--{name}"), value);
    let fonts = [
        font("vscode-font-family", "-apple-system, sans-serif".into()),
        font("vscode-font-weight", "normal".into()),
        font("vscode-font-size", "13px".into()),
        font("vscode-editor-font-family", code.0.to_string()),
        font("monaco-monospace-font", code.0.to_string()),
        font("vscode-editor-font-weight", "normal".into()),
        font("vscode-editor-font-size", format!("{}px", code.1)),
    ];
    let contrast = matches!(
        theme.kind,
        ThemeKind::HighContrastDark | ThemeKind::HighContrastLight
    );
    let light = theme.kind.is_light();
    nv_webview::theme_script(
        &theme.name,
        light,
        contrast,
        colors.chain(more).chain(fonts),
        start,
    )
}

impl WebPage {
    fn new(place: Place, host: String, cx: &App) -> WebPage {
        WebPage {
            place,
            page: None,
            _events: None,
            focus: cx.focus_handle(),
            bounds: Rc::default(),
            html: String::new(),
            scripts: false,
            roots: Vec::new(),
            commands: Value::Null,
            waiting: Vec::new(),
            loaded: false,
            state: None,
            icon: None,
            told: (false, false, 0),
            focused: false,
            host,
        }
    }

    /// Takes `IWebviewContentOptions`. Whether the page must be made again for them.
    fn take_options(&mut self, options: &Value) -> bool {
        let roots = options["localResourceRoots"].as_array().into_iter();
        self.roots = roots.flatten().filter_map(dto::file_of).collect();
        self.commands = options["enableCommandUris"].clone();
        let scripts = options["enableScripts"] == true;
        std::mem::replace(&mut self.scripts, scripts) != scripts
    }

    /// The place for it in a frame.
    fn element(&self) -> AnyElement {
        let (bounds, page) = (self.bounds.clone(), self.page.clone());
        div()
            .debug_selector(|| "extension-page".into())
            .track_focus(&self.focus)
            .on_key_down(move |ev: &KeyDownEvent, _, cx| {
                // The Edit menu's keys come to the window first.
                let keys = &ev.keystroke.modifiers;
                if !keys.platform || keys.control || keys.alt {
                    return;
                }
                let edit = match (&*ev.keystroke.key, keys.shift) {
                    ("c", false) => Edit::Copy,
                    ("x", false) => Edit::Cut,
                    ("v", false) => Edit::Paste,
                    ("a", false) => Edit::SelectAll,
                    ("z", false) => Edit::Undo,
                    ("z", true) => Edit::Redo,
                    _ => return,
                };
                if let Some(page) = &page {
                    page.edit(edit);
                    cx.stop_propagation();
                }
            })
            .size_full()
            .child(canvas(move |b, _, _| bounds.set(Some(b)), |_, _, _, _| {}).size_full())
            .into_any_element()
    }
}

/// A tab with a page: what its document shows.
struct PagePane {
    wb: gpui::WeakEntity<Workbench>,
    handle: String,
}

impl Render for PagePane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wb = self.wb.upgrade();
        // The workbench draws this while it is drawn itself; only its page is read.
        let page = wb.and_then(|wb| {
            wb.read(cx)
                .pages
                .all
                .get(&self.handle)
                .map(WebPage::element)
        });
        div().size_full().children(page)
    }
}

impl Workbench {
    /// Takes a call about pages; gives back `to` when it is not.
    pub(crate) fn exthost_page(
        &mut self,
        actor: &str,
        method: &str,
        args: &[Arg],
        to: Responder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Responder> {
        let arg = |n: usize| args.get(n).map_or(&Value::Null, Arg::json);
        let text = |n: usize| arg(n).as_str().unwrap_or_default();
        if !actor.starts_with("MainThreadWebview") {
            return Some(to);
        }
        self.pages_of_this_run(window, cx);
        let handle = text(0);
        match method {
            "$createWebviewPanel" => {
                self.exthost_open_page(text(1), arg(3), arg(4), window, cx);
            }
            "$disposeWebview" => {
                if let Some(Place::Tab(doc)) = self.pages.all.get(handle).map(|p| &p.place) {
                    let doc = *doc;
                    self.forget_document(doc);
                    self.focus_active_editor(window, cx);
                }
            }
            "$reveal" => {
                if let Some(Place::Tab(doc)) = self.pages.all.get(handle).map(|p| &p.place) {
                    let (doc, keep) = (*doc, arg(1)["preserveFocus"] == true);
                    let front = keep.then(|| window.focused(cx)).flatten();
                    self.show_document(doc, OpenMode::Pinned, window, cx);
                    if let Some(front) = front {
                        window.focus(&front, cx);
                    }
                }
            }
            "$setTitle" => {
                if let Some(Place::Tab(doc)) = self.pages.all.get(handle).map(|p| &p.place) {
                    let doc = *doc;
                    if let Some(d) = self.doc_mut(doc) {
                        d.virtual_name = Some(text(1).to_string());
                    }
                    self.refresh_name(doc, cx);
                }
            }
            "$setOptions" => {
                if let Some(page) = self.pages.all.get_mut(handle)
                    && page.take_options(arg(1))
                    && page.page.take().is_some()
                {
                    self.load_page(handle, window, cx);
                }
            }
            "$setHtml" => {
                if let Some(page) = self.pages.all.get_mut(handle) {
                    page.html = ours(text(1), &page.host);
                    self.load_page(handle, window, cx);
                }
            }
            "$postMessage" => {
                let page = self.pages.all.get_mut(handle);
                let there = page.is_some();
                if let Some(page) = page {
                    let message = ours(text(1), &page.host);
                    match &page.page {
                        Some(p) if page.loaded => p.post(&message),
                        _ => page.waiting.push(message),
                    }
                }
                to.reply(Reply::Json(json!(there)));
            }
            "$registerWebviewViewProvider" => {
                self.pages.providers.insert(text(1).to_string());
                cx.notify();
            }
            "$unregisterWebviewViewProvider" => {
                self.pages.providers.remove(handle);
                let view = self.pages.views.iter().find(|(v, _)| **v == handle);
                if let Some(view) = view.map(|(v, _)| *v) {
                    self.drop_view_page(view);
                }
            }
            "$show" => {
                if let Some(Place::View(view)) = self.pages.all.get(handle).map(|p| &p.place) {
                    let view = *view;
                    self.panes.set_collapsed(view, false);
                    cx.notify();
                }
            }
            "$setIconPath" => {
                let file = |which: &str| dto::file_of(&arg(1)[which]);
                let (light, dark) = (file("light"), file("dark"));
                let glyph = arg(1)["id"].as_str().and_then(nv_icons::codicon);
                let files = || {
                    Some(Picture::Files {
                        light: light.clone().or(dark.clone())?,
                        dark: dark.or(light)?,
                    })
                };
                let icon = glyph.map(Picture::Glyph).or_else(files);
                if let Some(page) = self.pages.all.get_mut(handle) {
                    page.icon = icon;
                    cx.notify();
                }
            }
            "$setWebviewViewTitle" | "$setWebviewViewDescription" | "$setWebviewViewBadge" => {
                let view = self.pages.views.iter().find(|(_, h)| **h == handle);
                if let Some(view) = view.map(|(v, _)| *v) {
                    self.name_page_view(view, method, arg(1), cx);
                }
            }
            // Serializers: a page does not come back after a restart.
            _ => return Some(to),
        }
        None
    }

    /// The pages of a host that is gone go too.
    fn pages_of_this_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let run = self.exthost.run();
        if self.pages.run == run {
            return;
        }
        self.pages.run = run;
        self.pages.providers.clear();
        self.pages.views.clear();
        let old: Vec<WebPage> = self.pages.all.drain().map(|(_, p)| p).collect();
        let mut closed = false;
        for page in old {
            if let Place::Tab(doc) = page.place {
                self.forget_document(doc);
                closed = true;
            }
        }
        if closed {
            self.focus_active_editor(window, cx);
        }
    }

    fn new_page(&mut self, place: Place, cx: &App) -> WebPage {
        self.pages.made += 1;
        WebPage::new(place, format!("p{}", self.pages.made), cx)
    }

    fn exthost_open_page(
        &mut self,
        handle: &str,
        init: &Value,
        show: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keep = show["preserveFocus"] == true;
        let front = keep.then(|| window.focused(cx)).flatten();
        self.exthost_focus_group(&show["viewColumn"]);
        let mut page = self.new_page(Place::Tab(0), cx);
        page.take_options(&init["webviewOptions"]);
        let wb = cx.weak_entity();
        let pane = cx.new(|_| PagePane {
            wb,
            handle: handle.to_string(),
        });
        let pane = PaneDoc {
            kind: PaneKind::Page(handle.to_string()),
            view: pane.into(),
            focus: page.focus.clone(),
        };
        let title = init["title"].as_str().unwrap_or_default();
        let doc = self.insert_pane(pane, Some(title), OpenMode::Pinned, window, cx);
        page.place = Place::Tab(doc);
        self.pages.all.insert(handle.to_string(), page);
        match front {
            Some(front) => window.focus(&front, cx),
            None => self.focus_active_editor(window, cx),
        }
    }

    /// Loads a page's content, from the start.
    fn load_page(&mut self, handle: &str, window: &mut Window, cx: &mut Context<Self>) {
        let theme = self.page_theme(true, cx);
        let Some(page) = self.pages.all.get_mut(handle) else {
            return;
        };
        page.loaded = false;
        if let Some(there) = &page.page {
            return there.load();
        }
        let state = page.state.as_deref().map(nv_webview::state_script);
        let options = Options {
            host: page.host.clone(),
            scripts: page.scripts,
            before: format!("{theme}\n{}", state.unwrap_or_default()),
        };
        let made = if cx.has_global::<RealPages>() {
            Page::new(window, &options)
        } else {
            Some(Page::new_test())
        };
        let Some((made, mut events)) = made else {
            self.show_error("Pages of extensions cannot be shown on this system.".to_string());
            return;
        };
        made.load();
        page.page = Some(Rc::new(made));
        let handle = handle.to_string();
        page._events = Some(cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = events.next().await {
                let handle = handle.clone();
                update_workbench(&this, cx, move |wb, window, cx| {
                    wb.page_event(&handle, event, window, cx)
                })
                .await;
            }
        }));
        cx.notify();
    }

    fn page_event(
        &mut self,
        handle: &str,
        event: PageEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.pages.all.get_mut(handle) else {
            return;
        };
        let Some(real) = page.page.clone() else {
            return;
        };
        match event {
            PageEvent::Loaded => {
                page.loaded = true;
                for message in std::mem::take(&mut page.waiting) {
                    real.post(&message);
                }
            }
            PageEvent::Message(message) => {
                if let Some(on) = self.exthost.on() {
                    let buffers = Arg::JsonWithBuffers(json!([]), Vec::new());
                    let args = vec![Arg::Json(json!(handle)), Arg::Json(json!(message)), buffers];
                    drop(on.host.call("ExtHostWebviews", "$onMessage", args));
                }
            }
            PageEvent::State(state) => {
                if let Place::View(view) = page.place {
                    self.pages.kept.insert(view, state.clone());
                }
                page.state = Some(state);
            }
            PageEvent::Link(to) => self.page_link(handle, &to, window, cx),
            PageEvent::Asked(id, path) => {
                if path == "/" {
                    let html = page.html.clone().into_bytes();
                    return real.answer(id, Some((html, kind_of("page/x.html".as_ref()).into())));
                }
                let Some(path) = path.strip_prefix(FILES).and_then(file_in) else {
                    return real.answer(id, None);
                };
                let roots = page.roots.clone();
                let file = cx
                    .background_executor()
                    .spawn(async move { read(&path, &roots) });
                let page = Rc::downgrade(&real);
                cx.spawn(async move |_, _| {
                    let file = file.await;
                    if let Some(page) = page.upgrade() {
                        page.answer(id, file);
                    }
                })
                .detach();
            }
            PageEvent::Focused => {
                page.focused = true;
                let focus = page.focus.clone();
                if let Place::Tab(doc) = page.place
                    && let Some(at) =
                        (self.groups.groups().iter()).position(|g| g.active_doc() == Some(doc))
                {
                    self.groups.focus_group(at);
                }
                window.focus(&focus, cx);
                cx.notify();
            }
        }
    }

    /// The user followed a link in a page.
    fn page_link(&mut self, handle: &str, to: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.pages.all.get(handle) else {
            return;
        };
        if let Some(command) = to.strip_prefix("command:") {
            let id = command.split('?').next().unwrap_or_default();
            let listed = page.commands.as_array();
            if page.commands == true || listed.is_some_and(|l| l.iter().any(|c| c == id)) {
                self.open_extension_link(to, window, cx);
            }
            return;
        }
        let files = format!("{SCHEME}://{}{FILES}", page.host);
        if let Some(path) = to.strip_prefix(&files).and_then(file_in) {
            self.open_path(path, window, cx);
        } else if ["https://", "http://", "mailto:"]
            .iter()
            .any(|s| to.starts_with(s))
        {
            cx.open_url(to);
        }
    }

    fn page_theme(&self, start: bool, cx: &App) -> String {
        let editor = &self.settings.settings().editor;
        let code = (&*editor.font_family, editor.font_size);
        // The colours of extensions are in no theme.
        let points = cx.try_global::<crate::extensions::Extensions>();
        let ids = points.into_iter().flat_map(|e| e.points.color_ids());
        let more = ids.filter_map(|id| {
            let color = crate::exthost_decorations::theme_color(id, cx)?;
            let color = gpui::Rgba::from(color);
            let part = |n: f32| (n * 255.0).round() as u8;
            let [r, g, b, a] = [color.r, color.g, color.b, color.a].map(part);
            Some((variable(id), format!("#{r:02x}{g:02x}{b:02x}{a:02x}")))
        });
        theme_of(cx.theme(), code, more, start)
    }

    /// Before a frame: what changed since the last one is told to pages and extensions.
    pub(crate) fn sync_pages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pages.covers.borrow_mut().clear();
        if self.pages.all.is_empty() {
            self.pages.theme = None;
            return;
        }
        if self.pages.run != self.exthost.run() {
            self.pages_of_this_run(window, cx);
        }
        // Tabs the user closed.
        let there = |p: &WebPage| match p.place {
            Place::Tab(doc) => self.doc(doc).is_some(),
            Place::View(_) => true,
        };
        let gone = (self.pages.all.iter()).filter(|(_, p)| !there(p));
        let gone: Vec<String> = gone.map(|(h, _)| h.clone()).collect();
        for handle in gone {
            self.pages.all.remove(&handle);
            if let Some(on) = self.exthost.on() {
                let args = vec![json!(handle)];
                on.tell("ExtHostWebviewPanels", "$onDidDisposeWebviewPanel", args);
            }
        }
        // The theme.
        let theme = cx.global::<crate::globals::ThemeGlobal>().0.clone();
        let old = self.pages.theme.replace(theme.clone());
        if old.is_some_and(|old| !Arc::ptr_eq(&old, &theme)) {
            let script = self.page_theme(false, cx);
            for page in self.pages.all.values().filter_map(|p| p.page.as_ref()) {
                page.run(&script);
            }
        }
        // Which tab is seen, and which has the keyboard.
        let mut states = Map::new();
        let front = self.groups.active_index();
        for (handle, page) in &mut self.pages.all {
            let focused = page.focus.is_focused(window);
            if focused != page.focused
                && let Some(real) = &page.page
            {
                real.focus(focused);
                page.focused = focused;
            }
            let Place::Tab(doc) = page.place else {
                continue;
            };
            let groups = self.groups.groups();
            let shown = groups.iter().position(|g| g.active_doc() == Some(doc));
            let at = shown.or_else(|| groups.iter().position(|g| g.contains(doc)));
            let now = (shown == Some(front), shown.is_some(), at.unwrap_or(0));
            if page.told != now {
                page.told = now;
                let state = json!({"active": now.0, "visible": now.1, "position": now.2});
                states.insert(handle.clone(), state);
            }
        }
        if !states.is_empty()
            && let Some(on) = self.exthost.on()
        {
            let method = "$onDidChangeWebviewPanelViewStates";
            on.tell("ExtHostWebviewPanels", method, vec![states.into()]);
        }
    }

    /// The views of the side bar that are pages and on screen now.
    pub(crate) fn page_views_shown(
        &mut self,
        shown: BTreeSet<&'static str>,
        cx: &mut Context<Self>,
    ) {
        let was = std::mem::replace(&mut self.pages.shown, shown.clone());
        for view in was.symmetric_difference(&shown) {
            let now = shown.contains(view);
            if now {
                self.exthost_wants(&format!("onView:{view}"), cx);
            }
            if let (Some(handle), Some(on)) = (self.pages.views.get(view), self.exthost.on()) {
                let args = vec![json!(handle), json!(now)];
                let method = "$onDidChangeWebviewViewVisibility";
                on.tell("ExtHostWebviewViews", method, args);
            }
        }
        for view in shown {
            let asked = self.pages.views.contains_key(view);
            if asked || !self.pages.providers.contains(view) {
                continue;
            }
            let handle = uuid::Uuid::new_v4().to_string();
            let mut page = self.new_page(Place::View(view), cx);
            page.state = self.pages.kept.get(view).cloned();
            let state = page.state.as_deref();
            let state = state.and_then(|s| serde_json::from_str::<Value>(s).ok());
            self.pages.views.insert(view, handle.clone());
            self.pages.all.insert(handle.clone(), page);
            if let Some(on) = self.exthost.on() {
                let title = self.panes.spec(view).map(|s| s.title);
                let args = [json!(handle), json!(view), json!(title), json!(state)];
                let args = args.into_iter().map(Arg::Json).collect();
                let method = "$resolveWebviewView";
                let call = on
                    .host
                    .call_cancellable("ExtHostWebviewViews", method, args)
                    .1;
                cx.background_executor()
                    .spawn(async move {
                        if let Err(why) = call.await {
                            tracing::warn!(view, %why, "a view was not made");
                        }
                    })
                    .detach();
            }
        }
    }

    fn drop_view_page(&mut self, view: &'static str) {
        if let Some(handle) = self.pages.views.remove(view) {
            self.pages.all.remove(&handle);
            if let Some(on) = self.exthost.on() {
                let args = vec![json!(handle)];
                on.tell("ExtHostWebviewViews", "$disposeWebviewView", args);
            }
        }
    }

    /// The icon an extension gave its tab.
    pub(crate) fn page_icon(&self, kind: &PaneKind) -> Option<&Picture> {
        let PaneKind::Page(handle) = kind else {
            return None;
        };
        self.pages.all.get(handle)?.icon.as_ref()
    }

    /// What has the keyboard while the page of `view` is used.
    pub(crate) fn page_view_focus(&self, view: &str) -> Option<gpui::FocusHandle> {
        let page = self.pages.all.get(self.pages.views.get(view)?)?;
        Some(page.focus.clone())
    }

    /// The page of a view of the side bar, once there is one.
    pub(crate) fn render_page_view(&self, view: &str) -> Option<AnyElement> {
        let page = self.pages.all.get(self.pages.views.get(view)?)?;
        page.page.is_some().then(|| page.element())
    }

    /// Goes into whatever is drawn over the tabs: pages let it through.
    pub(crate) fn covers_pages(&self) -> Option<AnyElement> {
        if self.pages.all.is_empty() {
            return None;
        }
        let covers = self.pages.covers.clone();
        let mark = canvas(move |b, _, _| covers.borrow_mut().push(b), |_, _, _, _| {});
        Some(mark.absolute().inset_0().into_any_element())
    }

    /// The last thing of a frame: each page goes where the frame has a place for it.
    pub(crate) fn place_pages(&self, window: &Window, cx: &App) -> Option<AnyElement> {
        let pages: Vec<_> = self
            .pages
            .all
            .values()
            .filter_map(|p| Some((p.page.clone()?, p.bounds.clone())))
            .collect();
        if pages.is_empty() {
            return None;
        }
        let covers = self.pages.covers.clone();
        covers
            .borrow_mut()
            .extend(self.context_menu_bounds(window, cx));
        // A dialog dims the whole window.
        let hidden = self.dialog_open();
        let place = move |_: Bounds<Pixels>, (): (), _: &mut Window, _: &mut App| {
            let covers = covers.borrow();
            for (page, bounds) in pages {
                let at = bounds.take().filter(|_| !hidden);
                if let Some(at) = at {
                    page.place(at, &covers);
                }
                page.show(at.is_some());
            }
        };
        let last = canvas(|_, _, _| (), place);
        Some(last.absolute().size_0().into_any_element())
    }

    /// The records of the pages in a test, in no order.
    #[doc(hidden)]
    pub fn page_records(&self) -> Vec<Rc<RefCell<Record>>> {
        let pages = self.pages.all.values().filter_map(|p| p.page.as_ref());
        pages.filter_map(|p| p.record()).collect()
    }

    /// As if each page had told an event.
    #[doc(hidden)]
    pub fn simulate_page(&self, event: impl Fn() -> PageEvent) {
        for page in self.pages.all.values().filter_map(|p| p.page.as_ref()) {
            page.simulate(event());
        }
    }
}

/// The file a part of an address names.
fn file_in(encoded: &str) -> Option<PathBuf> {
    let encoded = encoded.split(['?', '#']).next()?;
    let path = PathBuf::from(nv_lsp::document_link::decode(encoded)?);
    path.is_absolute().then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_the_pages_own() {
        let html = r#"<script src="https://file%2B.vscode-resource.vscode-cdn.net/a%20b/x.js">"#;
        assert_eq!(
            ours(html, "p3"),
            r#"<script src="nv-page://p3/@file/a%20b/x.js">"#
        );
        assert_eq!(
            ours("script-src 'self' https://*.vscode-cdn.net;", "p3"),
            "script-src 'self' nv-page:;"
        );
        assert_eq!(file_in("/a%20b/x.js?v=1"), Some("/a b/x.js".into()));
        assert_eq!(file_in("b/x.js"), None);
    }

    #[test]
    fn a_page_reads_only_its_folders() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("ui");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(dir.path().join("ui/a.css"), "x").unwrap();
        std::fs::write(dir.path().join("secret"), "x").unwrap();
        std::os::unix::fs::symlink(dir.path().join("secret"), root.join("link")).unwrap();
        let roots = [root.clone()];
        let (bytes, kind) = read(&dir.path().join("ui/a.css"), &roots).unwrap();
        assert_eq!((&*bytes, &*kind), (&b"x"[..], "text/css; charset=utf-8"));
        for other in [root.join("../secret"), root.join("link"), root.clone()] {
            assert!(read(&other, &roots).is_none(), "{}", other.display());
        }
        assert!(read(&dir.path().join("ui/a.css"), &[]).is_none());
    }
}
