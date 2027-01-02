//! The views extensions fill with trees (`TreeDataProvider`), in view containers of their own in
//! the side bar. A view is asked for its rows while it is on screen, a level at a time.
use crate::{
    context_menus::MenuRow,
    extension_commands::intern,
    extension_points::{Picture, Piece, Points, welcome_lines},
    extensions::Extensions,
    globals::{Commands, ThemeExt},
    layout as l,
    panel::PanelView,
    panes::{PaneBox, PaneSpec},
    search_view::SidebarView,
    theme_ext::{color, hsla_of},
    workbench::Workbench,
};
use gpui::{
    AnyElement, App, ClickEvent, Context, FocusHandle, Hsla, KeyDownEvent, MouseButton,
    MouseDownEvent, ScrollStrategy, SharedString, UniformListScrollHandle, Window, div, img,
    prelude::*, px, svg, uniform_list,
};
use nv_exthost::{Arg, CallError, Reply, dto};
use nv_icons::{FONT_FAMILY, Icon, icon};
use nv_keymap::ContextKeys;
use nv_widgets::context_menu::Entry;
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    ops::Range,
};

/// The id of an entry of a tree's menu, before its number.
const MENU_ID: &str = "notvscode.extensions.menu:";

/// The trees of a window, by view.
#[derive(Default)]
pub(crate) struct Trees {
    all: HashMap<&'static str, Tree>,
    /// The views that are on screen, as the host was told in its run of that number.
    told: (u64, BTreeSet<&'static str>),
    /// What the open menu's entries run.
    menu: Vec<(&'static str, Vec<Value>)>,
}

struct Tree {
    /// An extension fills it.
    filled: bool,
    nodes: HashMap<String, Node>,
    roots: Option<Vec<String>>,
    /// Which nodes the user opened or closed.
    open: HashMap<String, bool>,
    /// What is being asked for (`None`: the roots), and how often: a later answer wins.
    asked: HashMap<Option<String>, u64>,
    questions: u64,
    /// The rows on screen: a node and its depth.
    rows: Vec<(String, usize)>,
    selected: Option<String>,
    message: Option<String>,
    title: Option<&'static str>,
    description: Option<String>,
    /// The number on its icon.
    badge: usize,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Node {
    label: String,
    description: Option<String>,
    tooltip: Option<String>,
    /// The icon as it came: the font's with its colour, or pictures.
    icon: Option<NodeIcon>,
    /// The file it stands for.
    path: Option<std::path::PathBuf>,
    /// It can have children.
    folds: bool,
    /// It starts open.
    opens: bool,
    /// `contextValue`: menus ask for it as `viewItem`.
    context: String,
    command: Option<(String, Vec<Value>)>,
    ticked: Option<bool>,
    children: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq)]
enum NodeIcon {
    Glyph(char, Option<String>),
    Files(Picture),
}

/// Of a badge (`ViewBadge`); none when it is taken away.
fn number(badge: &Value) -> usize {
    let n = badge["value"].as_u64().unwrap_or(0);
    usize::try_from(n).unwrap_or(usize::MAX)
}

fn words(v: &Value) -> Option<String> {
    let text = v.as_str().or_else(|| v["value"].as_str());
    text.filter(|t| !t.is_empty()).map(str::to_string)
}

impl Node {
    fn of(item: &Value) -> Node {
        let path = dto::file_of(&item["resourceUri"]);
        let name = || {
            let name = path.as_ref().and_then(|p| p.file_name());
            name.map(|n| n.to_string_lossy().into_owned())
        };
        let glyph = item["themeIcon"]["id"].as_str().and_then(|id| {
            let tint = item["themeIcon"]["color"]["id"].as_str();
            let glyph = nv_icons::codicon(id.split('~').next()?)?;
            Some(NodeIcon::Glyph(glyph, tint.map(str::to_string)))
        });
        let files = || {
            let (light, dark) = (dto::file_of(&item["icon"]), dto::file_of(&item["iconDark"]));
            Some(NodeIcon::Files(Picture::Files {
                light: light.clone().or(dark.clone())?,
                dark: dark.or(light)?,
            }))
        };
        let label = item["label"]["label"].as_str().map(str::to_string);
        let command = item["command"]["id"].as_str().map(|id| {
            let given = item["command"]["arguments"].as_array();
            (id.to_string(), given.cloned().unwrap_or_default())
        });
        let state = item["collapsibleState"].as_i64().unwrap_or(0);
        Node {
            label: label.or_else(name).unwrap_or_default(),
            description: match &item["description"] {
                // `true`: made from the resource.
                Value::Bool(true) => path
                    .as_ref()
                    .and_then(|p| Some(p.parent()?.display().to_string())),
                other => words(other),
            },
            tooltip: words(&item["tooltip"]),
            icon: glyph.or_else(files),
            path,
            folds: state > 0,
            opens: state == 2,
            context: item["contextValue"].as_str().unwrap_or_default().into(),
            command,
            ticked: item["checkbox"]["isChecked"].as_bool(),
            children: None,
        }
    }
}

impl Tree {
    fn new(cx: &mut App) -> Tree {
        Tree {
            filled: false,
            nodes: HashMap::new(),
            roots: None,
            open: HashMap::new(),
            asked: HashMap::new(),
            questions: 0,
            rows: Vec::new(),
            selected: None,
            message: None,
            title: None,
            description: None,
            badge: 0,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// Takes away what an extension put there; what the user opened stays open.
    fn empty(&mut self) {
        self.filled = false;
        self.nodes.clear();
        self.asked.clear();
        self.rows.clear();
        (self.roots, self.selected, self.message) = (None, None, None);
        (self.title, self.description, self.badge) = (None, None, 0);
    }

    fn is_open(&self, handle: &str) -> bool {
        let node = self.nodes.get(handle).filter(|n| n.folds);
        node.is_some_and(|n| self.open.get(handle).copied().unwrap_or(n.opens))
    }

    /// Puts `items` under `parent`. Which of them are open, and so have to be asked for theirs.
    fn take(&mut self, parent: Option<&str>, items: &[Value]) -> Vec<String> {
        let mut handles = Vec::new();
        for item in items {
            let Some(handle) = item["handle"].as_str() else {
                continue;
            };
            self.update(handle, item);
            handles.push(handle.to_string());
        }
        let open = handles.iter().filter(|h| self.is_open(h)).cloned();
        let open = open.collect();
        match parent {
            None => self.roots = Some(handles),
            Some(parent) => {
                if let Some(node) = self.nodes.get_mut(parent) {
                    node.children = Some(handles);
                }
            }
        }
        self.lay_out();
        open
    }

    /// A node as it is now; its children stay until there are new ones.
    fn update(&mut self, handle: &str, item: &Value) {
        let mut node = Node::of(item);
        if let Some(old) = self.nodes.get_mut(handle) {
            node.children = old.children.take();
        }
        self.nodes.insert(handle.to_string(), node);
    }

    /// Works out the rows, and forgets nodes that are in no list any more.
    fn lay_out(&mut self) {
        let mut rows = Vec::new();
        let mut reached = HashSet::new();
        let roots = self.roots.as_deref().unwrap_or_default();
        let mut stack: Vec<(&str, usize, bool)> =
            roots.iter().rev().map(|h| (&**h, 0, true)).collect();
        while let Some((handle, depth, shown)) = stack.pop() {
            let Some(node) = self.nodes.get(handle) else {
                continue;
            };
            // A handle twice would go round for ever.
            if !reached.insert(handle.to_string()) {
                continue;
            }
            if shown {
                rows.push((handle.to_string(), depth));
            }
            let shown = shown && self.is_open(handle);
            let children = node.children.as_deref().unwrap_or_default();
            stack.extend(children.iter().rev().map(|c| (&**c, depth + 1, shown)));
        }
        self.rows = rows;
        self.nodes.retain(|h, _| reached.contains(h));
        if let Some(h) = &self.selected
            && !self.nodes.contains_key(h)
        {
            self.selected = None;
        }
    }

    fn row(&self, handle: &str) -> Option<usize> {
        self.rows.iter().position(|(h, _)| h == handle)
    }

    fn parent(&self, handle: &str) -> Option<String> {
        let row = self.row(handle)?;
        let depth = self.rows[row].1;
        let mut above = self.rows[..row].iter().rev();
        above.find(|(_, d)| *d < depth).map(|(h, _)| h.clone())
    }

    fn select(&mut self, handle: &str) {
        self.selected = Some(handle.to_string());
        if let Some(row) = self.row(handle) {
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
    }
}

/// An item of a tree as its extension's commands get it.
fn argument(view: &str, handle: &str) -> Vec<Value> {
    vec![json!({"$treeViewId": view, "$treeItemHandle": handle})]
}

/// The extension's command behind a menu entry with id `id`.
pub(crate) fn parse_menu_id(id: &str) -> Option<usize> {
    id.strip_prefix(MENU_ID)?.parse().ok()
}

fn points(cx: &App) -> Option<&Points> {
    Some(&cx.try_global::<Extensions>()?.points)
}

fn title_of(command: &str, cx: &App) -> String {
    let entry = cx.global::<Commands>().0.get(command);
    entry.map_or_else(|| command.to_string(), |e| e.meta.title.to_string())
}

/// The rows of `menu`; `runs` gets the commands their ids stand for.
fn rows_of(
    points: &Points,
    menu: &str,
    ctx: &ContextKeys,
    depth: usize,
    runs: &mut Vec<&'static str>,
    cx: &App,
) -> Vec<MenuRow> {
    let mut rows = Vec::new();
    for item in points.menu(menu, ctx) {
        let (title, entry) = match item.submenu {
            // One that is in itself ends somewhere.
            Some(_) if depth > 4 => continue,
            Some(label) => {
                let inner = rows_of(points, item.command, ctx, depth + 1, runs, cx);
                if inner.is_empty() {
                    continue;
                }
                let inner = crate::context_menus::entries_of(inner);
                (label.to_string(), Entry::submenu(label, inner))
            }
            None => {
                let title = title_of(item.command, cx);
                let entry = Entry::item(format!("{MENU_ID}{}", runs.len()), title.clone());
                runs.push(item.command);
                let keymap = &cx.global::<crate::globals::KeymapGlobal>().keymap;
                let binding = keymap.primary_binding_for(item.command, ctx);
                let entry = match binding {
                    Some(b) => entry.with_keybinding(nv_keymap::mac_label(&b)),
                    None => entry,
                };
                (title, entry)
            }
        };
        rows.push(MenuRow {
            group: item.group.clone(),
            order: item.order as f32,
            title,
            entry,
        });
    }
    rows
}

/// `picture` in the one colour `tint` (a container's icon is a mask).
fn mask(picture: &Picture, size: f32, tint: Hsla, cx: &App) -> AnyElement {
    match picture {
        Picture::Glyph(c) => glyph(*c, size, tint),
        Picture::Files { light, dark } => {
            let file = if cx.theme().kind.is_light() {
                light
            } else {
                dark
            };
            let file = file.to_string_lossy().into_owned();
            let drawn = svg().external_path(file).size(px(size)).text_color(tint);
            drawn.into_any_element()
        }
    }
}

fn glyph(c: char, size: f32, tint: Hsla) -> AnyElement {
    div()
        .flex_none()
        .font_family(FONT_FAMILY)
        .text_size(px(size))
        .line_height(px(size))
        .text_color(tint)
        .child(c.to_string())
        .into_any_element()
}

/// `picture` in its own colours.
pub(crate) fn picture(picture: &Picture, size: f32, tint: Hsla, cx: &App) -> AnyElement {
    match picture {
        Picture::Glyph(c) => glyph(*c, size, tint),
        Picture::Files { light, dark } => {
            let file = if cx.theme().kind.is_light() {
                light
            } else {
                dark
            };
            img(file.clone()).size(px(size)).into_any_element()
        }
    }
}

fn tip(text: impl Into<SharedString>, cx: &mut App) -> gpui::AnyView {
    let text = text.into().to_string();
    cx.new(|_| crate::code_actions::ReasonTip(text)).into()
}

impl Workbench {
    /// The extensions' items of the activity bar.
    pub(crate) fn extension_activity(
        &self,
        shown: Option<SidebarView>,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let t = cx.theme();
        let Some(points) = points(cx) else {
            return Vec::new();
        };
        let bars = points.containers.iter().filter(|c| !c.in_panel);
        let item = |c: &crate::extension_points::Container| {
            let (id, title) = (c.id, c.title);
            let badge = self.container_badge(id, cx);
            let active = shown == Some(SidebarView::Extension(id));
            let (tint, back) = if active {
                let back = t.color("activityBar.activeBackground").map(hsla_of);
                let other = || color(t, "modernActivityBarItem.activeBackground");
                let tint = color(t, "modernActivityBarItem.activeForeground");
                (tint, Some(back.unwrap_or_else(other)))
            } else {
                (color(t, "activityBar.inactiveForeground"), None)
            };
            let plain = Picture::Glyph(Icon::Extensions.glyph());
            let drawn = mask(
                c.icon.as_ref().unwrap_or(&plain),
                l::ACTIVITY_ICON,
                tint,
                cx,
            );
            div()
                .id(id)
                .debug_selector(move || format!("activity-{id}"))
                .tooltip(move |_, cx| tip(title, cx))
                .h(px(l::ACTIVITY_ITEM_HEIGHT))
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .when_some(back, |d, back| d.bg(back))
                        .size(px(l::ACTIVITY_INDICATOR))
                        .rounded(px(l::ACTIVITY_INDICATOR_RADIUS))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(drawn),
                )
                .relative()
                .children((badge > 0).then(|| crate::parts::activity_badge(badge, cx)))
                .on_click(cx.listener(move |wb, _, window, cx| {
                    wb.click_activity(SidebarView::Extension(id), window, cx)
                }))
                .into_any_element()
        };
        bars.map(item).collect()
    }

    /// A view's rows (indented by two spaces a level, with the description), or what it says in
    /// place of rows. For tests.
    #[doc(hidden)]
    pub fn extension_tree_rows(&self, view: &str) -> Vec<String> {
        let Some(tree) = self.trees.all.get(view) else {
            return Vec::new();
        };
        let row = |(handle, depth): &(String, usize)| {
            let node = &tree.nodes[handle];
            let description = node.description.as_deref().unwrap_or_default();
            let text = format!("{}{} {description}", "  ".repeat(*depth), node.label);
            text.trim_end().to_string()
        };
        let rows = tree.rows.iter().map(row);
        tree.message.iter().cloned().chain(rows).collect()
    }

    /// The title of the side bar when it shows container `id`.
    pub(crate) fn extension_title(&self, id: &str, cx: &App) -> &'static str {
        points(cx)
            .and_then(|p| p.container(id))
            .map_or("Extension", |c| c.title)
    }

    /// Before each frame: which views are on screen decides what is asked for.
    pub(crate) fn sync_extension_views(&mut self, cx: &mut Context<Self>) {
        let has_panels = points(cx).is_some_and(|p| p.containers.iter().any(|c| c.in_panel));
        if has_panels || !self.panel_extras.is_empty() {
            let ctx = self.context(cx);
            // A container none of whose views show is not there.
            let there = |p: &Points| {
                let all = p.containers.iter().filter(|c| c.in_panel);
                let all = all.filter(|c| p.views_of(c.id).any(|v| v.shows(&ctx)));
                all.map(|c| PanelView::Extension(c.id, c.title)).collect()
            };
            self.panel_extras = points(cx).map_or(Vec::new(), there);
        }
        if matches!(self.panel_view, PanelView::Extension(..))
            && !self.panel_extras.contains(&self.panel_view)
        {
            self.panel_view = PanelView::default();
        }
        let (mut shown, mut pages) = (BTreeSet::new(), BTreeSet::new());
        if let SidebarView::Extension(container) = self.sidebar_view {
            let drawn = self.sidebar_drawn();
            if !self.views_of_container(container, drawn, &mut shown, &mut pages, cx) {
                // Its extension is gone.
                self.sidebar_view = SidebarView::Explorer;
            }
        }
        if let PanelView::Extension(container, _) = self.panel_view {
            let drawn = self.panel_visible;
            self.views_of_container(container, drawn, &mut shown, &mut pages, cx);
        }
        self.page_views_shown(pages, cx);
        if !(shown.is_empty() && self.trees.told.1.is_empty()) {
            self.extension_views_shown(shown, cx);
        }
    }

    /// Takes up the views of `container`, and adds those that are on screen when it is `drawn`
    /// to the trees and the pages shown. Whether it has any view.
    fn views_of_container(
        &mut self,
        container: &'static str,
        drawn: bool,
        shown: &mut BTreeSet<&'static str>,
        pages: &mut BTreeSet<&'static str>,
        cx: &mut Context<Self>,
    ) -> bool {
        let ctx = self.context(cx);
        let Some(points) = points(cx) else {
            return false;
        };
        let mut any = false;
        for v in points.views_of(container) {
            any = true;
            let spec = PaneSpec {
                id: v.id,
                title: v.name,
                order: 0,
                weight: 1,
                collapsed_by_default: v.collapsed,
                focus_command: "",
            };
            let shows = v.shows(&ctx);
            self.panes.register(container, spec);
            self.panes.set_visible(spec.id, shows);
            if drawn && shows && !self.panes.is_collapsed(spec.id) {
                if v.is_web {
                    pages.insert(spec.id);
                } else {
                    shown.insert(spec.id);
                }
            }
        }
        any
    }

    /// The view of a container that is shown without a header: the only one there is in a
    /// container of the panel.
    fn lone_view(&self, container: &str) -> Option<&'static str> {
        match self.panes.visible(container)[..] {
            [one] => Some(one),
            _ => None,
        }
    }

    /// The body of the panel while it shows an extension's container.
    pub(crate) fn render_panel_views(
        &self,
        container: &'static str,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Some(view) = self.lone_view(container) else {
            return self.render_views(container, &self.panel_panes_height, window, cx);
        };
        let mut ctx = self.context(cx);
        ctx.set("view", view);
        let body = self.render_page_view(view);
        div()
            .debug_selector(move || format!("{view}-body"))
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(body.unwrap_or_else(|| self.render_tree(view, &ctx, window, cx)))
            .into_any_element()
    }

    /// The buttons of the lone view of the panel's container, in the panel's title.
    pub(crate) fn panel_view_actions(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let PanelView::Extension(container, _) = self.panel_view else {
            return Vec::new();
        };
        let Some(view) = self.lone_view(container) else {
            return Vec::new();
        };
        let mut ctx = self.context(cx);
        ctx.set("view", view);
        self.render_view_actions(view, &ctx, cx)
    }

    /// The rows of extensions' containers in the menu of the panel's tabs.
    pub(crate) fn panel_extension_rows(&self) -> Vec<MenuRow> {
        let row = |(n, view): (usize, &PanelView)| MenuRow {
            group: "2_views".into(),
            order: 100. + n as f32,
            title: view.title().into(),
            entry: Entry::item(view.key(), view.title()).checked(self.panel_pinned(*view)),
        };
        self.panel_extras.iter().enumerate().map(row).collect()
    }

    /// `<container>` in the panel: its tab is kept or hidden.
    pub(crate) fn toggle_extension_panel(
        &mut self,
        container: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = self.panel_extras.iter().find(|v| v.key() == container);
        if let Some(view) = view.copied() {
            self.toggle_panel_view_pinned(view, window, cx);
        }
    }

    /// Shows container `id` of an extension.
    pub(crate) fn open_extension_container(
        &mut self,
        id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(c) = points(cx).and_then(|p| p.container(id)) else {
            return;
        };
        if c.in_panel {
            self.panel_view = PanelView::Extension(c.id, c.title);
            self.show_panel(window, cx);
        } else {
            self.sidebar_visible = true;
            self.sidebar_view = SidebarView::Extension(c.id);
            self.note_session_dirty(cx);
        }
        // What it shows is settled now, not at the next frame.
        self.sync_extension_views(cx);
        cx.notify();
    }

    /// `<view>.focus`: shows a view of an extension and gives it the keyboard.
    pub(crate) fn focus_extension_view(
        &mut self,
        id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(container) = points(cx).and_then(|p| p.view(id)).map(|v| v.container) else {
            return;
        };
        self.open_extension_container(container, window, cx);
        self.panes.set_collapsed(id, false);
        self.sync_extension_views(cx);
        let tree = self.trees.all.get(id).map(|t| t.focus.clone());
        if let Some(focus) = self.page_view_focus(id).or(tree) {
            window.focus(&focus, cx);
        }
    }

    /// Another host than before knows of nothing yet, and what the last one showed is gone.
    fn trees_of_this_run(&mut self) {
        let run = self.exthost.run();
        if self.trees.told.0 != run {
            self.trees.told = (run, BTreeSet::new());
            self.trees.all.values_mut().for_each(Tree::empty);
        }
    }

    fn extension_views_shown(&mut self, shown: BTreeSet<&'static str>, cx: &mut Context<Self>) {
        self.trees_of_this_run();
        if self.trees.told.1 == shown {
            return;
        }
        let new: Vec<&'static str> = shown.difference(&self.trees.told.1).copied().collect();
        if let Some(on) = self.exthost.on() {
            for gone in self.trees.told.1.difference(&shown) {
                if self.trees.all.get(gone).is_some_and(|t| t.filled) {
                    let args = vec![json!(gone), json!(false)];
                    on.tell("ExtHostTreeViews", "$setVisible", args);
                }
            }
        }
        self.trees.told.1 = shown;
        for view in new {
            let tree = self.trees.all.entry(view).or_insert_with(|| Tree::new(cx));
            if tree.filled {
                self.tree_appears(view, cx);
            } else {
                self.exthost_wants(&format!("onView:{view}"), cx);
            }
        }
        // Starting the host counts as another run, in which these were on screen from the start.
        self.trees.told.0 = self.exthost.run();
    }

    fn tree_appears(&mut self, view: &'static str, cx: &mut Context<Self>) {
        if let Some(on) = self.exthost.on() {
            let args = vec![json!(view), json!(true)];
            on.tell("ExtHostTreeViews", "$setVisible", args);
        }
        self.tree_load(view, None, cx);
    }

    /// Asks for the children of `parent`.
    fn tree_load(&mut self, view: &'static str, parent: Option<String>, cx: &mut Context<Self>) {
        let (Some(on), Some(tree)) = (self.exthost.on(), self.trees.all.get_mut(view)) else {
            return;
        };
        tree.questions += 1;
        let (number, run) = (tree.questions, self.trees.told.0);
        tree.asked.insert(parent.clone(), number);
        let args = std::iter::once(json!(view)).chain(parent.iter().map(|p| json!([p])));
        let args = args.map(Arg::Json).collect();
        let call = on.host.call("ExtHostTreeViews", "$getChildren", args);
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            let take = move |wb: &mut Workbench, cx: &mut Context<Workbench>| {
                if wb.trees.told.0 != run {
                    return;
                }
                let Some(tree) = wb.trees.all.get_mut(view) else {
                    return;
                };
                if tree.asked.get(&parent) != Some(&number) {
                    return;
                }
                tree.asked.remove(&parent);
                let items = match answer {
                    // `[[0, ...items]]`, or nothing when there is no such node any more.
                    Ok(Reply::Json(v)) => v[0].as_array().cloned().unwrap_or_default(),
                    Ok(_) => Vec::new(),
                    Err(why) => {
                        tracing::warn!(view, %why, "a tree could not be read");
                        if let (None, CallError::Failed(_)) = (&parent, &why) {
                            tree.message = Some(why.to_string());
                        }
                        Vec::new()
                    }
                };
                let items = items.get(1..).unwrap_or_default();
                for open in tree.take(parent.as_deref(), items) {
                    wb.tree_load(view, Some(open), cx);
                }
                cx.notify();
            };
            crate::documents::update_workbench_app(&this, window, cx, take).await;
        })
        .detach();
    }

    /// Takes a call about a tree.
    pub(crate) fn exthost_tree(&mut self, method: &str, args: &[Arg], cx: &mut Context<Self>) {
        let arg = |n: usize| args.get(n).map_or(&Value::Null, Arg::json);
        let Some(view) = arg(0).as_str().map(intern) else {
            return;
        };
        self.trees_of_this_run();
        let on_screen = self.trees.told.1.contains(view);
        let tree = self.trees.all.entry(view).or_insert_with(|| Tree::new(cx));
        match method {
            "$registerTreeViewDataProvider" => {
                tree.empty();
                tree.filled = true;
                if on_screen {
                    self.tree_appears(view, cx);
                }
            }
            "$disposeTree" => tree.empty(),
            "$setMessage" => tree.message = words(arg(1)),
            "$setBadge" => tree.badge = number(arg(1)),
            "$setTitle" => {
                tree.title = arg(1).as_str().map(intern);
                tree.description = words(arg(2));
            }
            "$refresh" => {
                let changed = arg(1).as_object().filter(|o| !o.is_empty());
                let again: Vec<Option<String>> = match changed {
                    None => vec![None],
                    Some(items) => {
                        for (handle, item) in items {
                            if tree.nodes.contains_key(handle) {
                                tree.update(handle, item);
                            }
                        }
                        tree.lay_out();
                        let open = items.keys().filter(|h| tree.is_open(h));
                        open.map(|h| Some(h.clone())).collect()
                    }
                };
                if on_screen {
                    for parent in again {
                        self.tree_load(view, parent, cx);
                    }
                } else if changed.is_none() {
                    // Asked for when it is seen.
                    tree.roots = None;
                }
            }
            "$reveal" => {
                let parents = arg(1)["parentChain"].as_array().into_iter().flatten();
                for parent in parents.filter_map(|p| p["handle"].as_str()) {
                    tree.open.insert(parent.to_string(), true);
                }
                tree.lay_out();
                let handle = arg(1)["item"]["handle"].as_str();
                if let Some(handle) = handle.filter(|h| tree.nodes.contains_key(*h))
                    && arg(2)["select"] != false
                {
                    tree.select(handle);
                }
            }
            _ => return,
        }
        cx.notify();
    }

    /// What an extension calls its view that is a web page, and the number on its icon.
    pub(crate) fn name_page_view(
        &mut self,
        view: &'static str,
        method: &str,
        to: &Value,
        cx: &mut Context<Self>,
    ) {
        let tree = self.trees.all.entry(view).or_insert_with(|| Tree::new(cx));
        match method {
            "$setWebviewViewTitle" => tree.title = to.as_str().map(intern),
            "$setWebviewViewDescription" => tree.description = words(to),
            _ => tree.badge = number(to),
        }
        cx.notify();
    }

    /// The number on the icon of container `id`: of all its views.
    fn container_badge(&self, id: &str, cx: &App) -> usize {
        let views = points(cx).into_iter().flat_map(|p| &p.views);
        let of = views.filter(|v| v.container == id);
        of.filter_map(|v| Some(self.trees.all.get(v.id)?.badge))
            .sum()
    }

    fn tree_toggle(&mut self, view: &'static str, handle: &str, cx: &mut Context<Self>) {
        let Some(tree) = self.trees.all.get_mut(view) else {
            return;
        };
        let open = !tree.is_open(handle);
        tree.open.insert(handle.to_string(), open);
        let asks = open && tree.nodes.get(handle).is_some_and(|n| n.children.is_none());
        tree.lay_out();
        if let Some(on) = self.exthost.on() {
            let args = vec![json!(view), json!(handle), json!(open)];
            on.tell("ExtHostTreeViews", "$setExpanded", args);
        }
        if asks {
            self.tree_load(view, Some(handle.to_string()), cx);
        }
        cx.notify();
    }

    fn tree_select(&mut self, view: &'static str, handle: &str, cx: &mut Context<Self>) {
        let Some(tree) = self.trees.all.get_mut(view) else {
            return;
        };
        if tree.selected.as_deref() != Some(handle) {
            tree.select(handle);
            if let Some(on) = self.exthost.on() {
                let args = vec![json!(view), json!([handle]), json!(handle)];
                on.tell("ExtHostTreeViews", "$setSelectionAndFocus", args);
            }
        }
        cx.notify();
    }

    /// A click on a row or Enter: runs its command, or folds it when it has none.
    fn tree_open(
        &mut self,
        view: &'static str,
        handle: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tree_select(view, handle, cx);
        let node = self.trees.all.get(view).and_then(|t| t.nodes.get(handle));
        let Some(node) = node else {
            return;
        };
        match node.command.clone() {
            Some((id, given)) => self.exthost_any_command(&id, given, window, cx),
            None if node.folds => self.tree_toggle(view, handle, cx),
            None => {}
        }
    }

    fn tree_tick(&mut self, view: &'static str, handle: &str, cx: &mut Context<Self>) {
        let tree = self.trees.all.get_mut(view);
        let Some(node) = tree.and_then(|t| t.nodes.get_mut(handle)) else {
            return;
        };
        let ticked = !node.ticked.unwrap_or_default();
        node.ticked = Some(ticked);
        if let Some(on) = self.exthost.on() {
            let update = json!([{"treeItemHandle": handle, "newState": ticked}]);
            let args = vec![json!(view), update];
            on.tell("ExtHostTreeViews", "$changeCheckboxState", args);
        }
        cx.notify();
    }

    fn on_tree_key(
        &mut self,
        view: &'static str,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let m = ev.keystroke.modifiers;
        if m.control || m.alt || m.platform || m.shift {
            return;
        }
        let Some(tree) = self.trees.all.get(view) else {
            return;
        };
        let Some(last) = tree.rows.len().checked_sub(1) else {
            return;
        };
        let at = tree.selected.as_deref().and_then(|h| tree.row(h));
        let current = at.map(|row| tree.rows[row].0.clone());
        let to = match ev.keystroke.key.as_str() {
            "down" => at.map_or(0, |a| (a + 1).min(last)),
            "up" => at.map_or(last, |a| a.saturating_sub(1)),
            "home" => 0,
            "end" => last,
            key @ ("left" | "right" | "enter" | "space") => {
                let Some(current) = current else {
                    return;
                };
                let (folds, open) = (tree.nodes[&current].folds, tree.is_open(&current));
                match key {
                    "enter" => self.tree_open(view, &current, window, cx),
                    "space" if tree.nodes[&current].ticked.is_some() => {
                        self.tree_tick(view, &current, cx)
                    }
                    "left" if open => self.tree_toggle(view, &current, cx),
                    "left" => {
                        if let Some(parent) = tree.parent(&current) {
                            self.tree_select(view, &parent, cx);
                        }
                    }
                    "right" if folds && !open => self.tree_toggle(view, &current, cx),
                    _ => return,
                }
                return cx.stop_propagation();
            }
            _ => return,
        };
        let handle = tree.rows[to].0.clone();
        self.tree_select(view, &handle, cx);
        cx.stop_propagation();
    }

    /// The menu of a row.
    fn tree_menu(
        &mut self,
        view: &'static str,
        handle: &str,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::context_menus::{MenuTarget, Restore, pointer_anchor};
        self.tree_select(view, handle, cx);
        let node = self.trees.all.get(view).and_then(|t| t.nodes.get(handle));
        let Some(node) = node else {
            return;
        };
        let mut ctx = self.context(cx);
        ctx.set("view", view);
        ctx.set("viewItem", node.context.as_str());
        let given = argument(view, handle);
        let entries = self.extension_menu("view/item/context", &ctx, &given, cx);
        let nothing = nv_command::Args::none();
        let (anchor, back) = (pointer_anchor(position), Restore::Previous);
        self.present_context_menu(
            entries,
            anchor,
            nothing,
            back,
            MenuTarget::Global,
            window,
            cx,
        );
    }

    /// The entries extensions have for `menu`, whose commands get `given`.
    fn extension_menu(
        &mut self,
        menu: &str,
        ctx: &ContextKeys,
        given: &[Value],
        cx: &App,
    ) -> Vec<Entry> {
        let rows = self.extension_menu_rows(menu, ctx, given, cx);
        crate::context_menus::entries_of(rows.into_iter().filter(|r| r.group != "inline"))
    }

    /// The rows extensions have for `menu`, whose commands get `given`.
    pub(crate) fn extension_menu_rows(
        &mut self,
        menu: &str,
        ctx: &ContextKeys,
        given: &[Value],
        cx: &App,
    ) -> Vec<MenuRow> {
        let mut runs = Vec::new();
        let rows = points(cx).map_or(Vec::new(), |p| rows_of(p, menu, ctx, 0, &mut runs, cx));
        let runs = runs.into_iter().map(|command| (command, given.to_vec()));
        self.trees.menu = runs.collect();
        rows
    }

    /// Entry `n` of the menu was chosen.
    pub(crate) fn run_extension_menu(
        &mut self,
        n: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((id, given)) = self.trees.menu.get(n).cloned() {
            self.exthost_any_command(id, given, window, cx);
        }
    }

    /// The body of the side bar while it shows an extension's container.
    pub(crate) fn render_extension_views(
        &self,
        container: &'static str,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        self.render_views(container, &self.panes_height, window, cx)
    }

    fn render_views(
        &self,
        container: &'static str,
        height: &std::rc::Rc<std::cell::Cell<f32>>,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let boxes = self.panes.layout(container, height.get());
        let ctx = self.context(cx);
        let measure = height.clone();
        let panes = boxes
            .iter()
            .map(|b| self.render_extension_pane(b, &ctx, window, cx));
        div()
            .debug_selector(|| "extension-views".into())
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                gpui::canvas(
                    move |b, _, _| measure.set(f32::from(b.size.height)),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .children(panes)
            .into_any_element()
    }

    fn render_extension_pane(
        &self,
        b: &PaneBox,
        ctx: &ContextKeys,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = b.id;
        let collapsed = self.panes.is_collapsed(id);
        let tree = self.trees.all.get(id);
        let name = self.panes.spec(id).map_or("", |s| s.title);
        let title = tree.and_then(|t| t.title).unwrap_or(name);
        let description = tree.and_then(|t| t.description.clone());
        let mut ctx = ctx.clone();
        ctx.set("view", id);
        let actions = if collapsed {
            Vec::new()
        } else {
            self.render_view_actions(id, &ctx, cx)
        };
        let actions = vec![
            div()
                .flex()
                .invisible()
                .group_hover(id, |d| d.visible())
                .children(actions)
                .into_any_element(),
        ];
        let header = self.render_pane_header(id, title, description, collapsed, actions, cx);
        let body = (!collapsed).then(|| {
            div()
                .debug_selector(move || format!("{id}-body"))
                .h(px(b.body))
                .flex_none()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(match self.render_page_view(id) {
                    Some(page) => page,
                    None => self.render_tree(id, &ctx, window, cx),
                })
        });
        div()
            .group(id)
            .flex()
            .flex_col()
            .flex_none()
            .child(header)
            .children(body)
            .into_any_element()
    }

    /// The buttons of a view's header (the `navigation` group of `view/title`).
    fn render_view_actions(
        &self,
        view: &'static str,
        ctx: &ContextKeys,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(points) = points(cx) else {
            return Vec::new();
        };
        let given = json!({
            "$treeViewId": view, "$focusedTreeItem": true, "$selectedTreeItems": true,
        });
        let shown = points.menu("view/title", ctx);
        let shown = shown.filter(|i| i.group == "navigation");
        shown
            .map(|i| self.render_view_button(i.command, vec![given.clone()], points, cx))
            .collect()
    }

    /// The buttons extensions add beside the tabs of group `gi` while it is the active one.
    pub(crate) fn extension_title_buttons(&self, gi: usize, cx: &Context<Self>) -> Vec<AnyElement> {
        let menu = "editor/title";
        let Some(points) = points(cx).filter(|p| p.has_menu(menu)) else {
            return Vec::new();
        };
        if gi != self.groups.active_index() {
            return Vec::new();
        }
        let doc = self
            .groups
            .active_doc()
            .and_then(|d| self.exthost_uri_of(d));
        let given: Vec<Value> = doc.map(|(uri, _)| uri).into_iter().collect();
        let ctx = self.context(cx);
        let shown = points.menu(menu, &ctx).filter(|i| i.group == "navigation");
        shown
            .map(|i| self.render_view_button(i.command, given.clone(), points, cx))
            .collect()
    }

    pub(crate) fn render_view_button(
        &self,
        command: &'static str,
        given: Vec<Value>,
        points: &Points,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = cx.theme();
        let tint = color(t, "icon.foreground");
        let title = title_of(command, cx);
        let hover = color(t, "toolbar.hoverBackground");
        let base = div()
            .id(command)
            .debug_selector(move || command.to_string())
            .flex_none()
            .h(px(l::TOOLBAR_BUTTON))
            .min_w(px(l::TOOLBAR_BUTTON))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(l::LIST_ROW_RADIUS))
            .hover(move |d| d.bg(hover))
            .on_click(cx.listener(move |wb, _, window, cx| {
                cx.stop_propagation();
                wb.exthost_any_command(command, given.clone(), window, cx)
            }));
        match points.icon(command) {
            Some(icon) => base
                .child(picture(icon, l::TOOLBAR_ICON, tint, cx))
                .tooltip(move |_, cx| tip(title.clone(), cx)),
            None => base.px(px(4.)).child(title),
        }
        .into_any_element()
    }

    fn render_tree(
        &self,
        view: &'static str,
        ctx: &ContextKeys,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = cx.theme();
        let tree = self.trees.all.get(view);
        let says = |text: String| {
            div()
                .debug_selector(move || format!("{view}-message"))
                .flex_none()
                .pt(px(4.))
                .pr(px(12.))
                .pb(px(4.))
                .pl(px(18.))
                .text_color(color(t, "descriptionForeground"))
                .child(text)
                .into_any_element()
        };
        let message = tree.and_then(|t| t.message.clone());
        let rows = tree.map_or(0, |t| t.rows.len());
        let Some(tree) = tree.filter(|_| rows > 0) else {
            let waits = match tree {
                Some(t) if t.filled => t.roots.is_none(),
                _ => self.exthost.is_starting(),
            };
            let body = match message {
                Some(message) => says(message),
                None if waits => says("Loading...".into()),
                None => self.render_welcome(view, ctx, cx),
            };
            return body;
        };
        let focused = tree.focus.is_focused(window);
        let ctx = ctx.clone();
        let list = uniform_list(
            view,
            rows,
            cx.processor(move |wb: &mut Workbench, range: Range<usize>, _, cx| {
                // The same kind of item has the same buttons.
                let mut buttons = HashMap::new();
                range
                    .filter_map(|row| {
                        let drawn =
                            wb.render_extension_row(view, row, focused, &ctx, &mut buttons, cx)?;
                        Some(crate::parts::list_item(drawn))
                    })
                    .collect()
            }),
        )
        .track_scroll(&tree.scroll)
        .flex_1();
        div()
            .id(format!("{view}-tree"))
            .track_focus(&tree.focus)
            .on_key_down(cx.listener(move |wb, ev: &KeyDownEvent, window, cx| {
                wb.on_tree_key(view, ev, window, cx)
            }))
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .children(message.map(says))
            .child(list)
            .into_any_element()
    }

    fn render_extension_row(
        &self,
        view: &'static str,
        row: usize,
        focused: bool,
        ctx: &ContextKeys,
        buttons: &mut HashMap<String, Vec<&'static str>>,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let t = cx.theme();
        let tree = self.trees.all.get(view)?;
        let (handle, depth) = tree.rows.get(row)?;
        let node = tree.nodes.get(handle)?;
        let selected = tree.selected.as_ref() == Some(handle);
        let (back, mut fg) = if focused {
            (
                color(t, "list.activeSelectionBackground"),
                color(t, "list.activeSelectionForeground"),
            )
        } else {
            (
                color(t, "list.inactiveSelectionBackground"),
                color(t, "list.inactiveSelectionForeground"),
            )
        };
        if !selected {
            fg = color(t, "sideBar.foreground");
        }
        let points = points(cx)?;
        let inline = buttons.entry(node.context.clone()).or_insert_with(|| {
            let mut ctx = ctx.clone();
            ctx.set("viewItem", node.context.as_str());
            let items = points.menu("view/item/context", &ctx);
            let items = items.filter(|i| i.group == "inline");
            items.map(|i| i.command).collect()
        });
        let given = argument(view, handle);
        let inline = inline
            .iter()
            .map(|c| self.render_view_button(c, given.clone(), points, cx));
        let inline: Vec<AnyElement> = inline.collect();
        let group: SharedString = format!("{view}-row-{row}").into();
        let drawn = match (&node.icon, &node.path) {
            (Some(NodeIcon::Glyph(c, tint)), _) => {
                let tint = tint.as_deref().and_then(|id| t.color(id)).map(hsla_of);
                let plain = if selected {
                    fg
                } else {
                    color(t, "icon.foreground")
                };
                Some(glyph(*c, 16., tint.unwrap_or(plain)))
            }
            (Some(NodeIcon::Files(p)), _) => Some(picture(p, 16., fg, cx)),
            (None, Some(path)) => {
                Some(crate::file_icons::file_icon(path, 13., fg, cx).into_any_element())
            }
            (None, None) => None,
        };
        let (h_row, h_twist, h_menu, h_tick) = (
            handle.clone(),
            handle.clone(),
            handle.clone(),
            handle.clone(),
        );
        let open = tree.is_open(handle);
        let about = node.tooltip.clone().unwrap_or_else(|| node.label.clone());
        let twistie = div()
            .id((view, row))
            .debug_selector({
                let group = group.clone();
                move || format!("{group}-twistie")
            })
            .flex_none()
            .w(px(l::TREE_TWISTIE_WIDTH))
            .mr(px(l::TREE_TWISTIE_PADDING))
            .flex()
            .justify_center()
            .when(node.folds, |d| {
                let way = if open {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                };
                d.child(icon(way, px(16.), color(t, "icon.foreground")))
                    .on_click(cx.listener(move |wb, _, _, cx| {
                        cx.stop_propagation();
                        wb.tree_toggle(view, &h_twist, cx)
                    }))
            });
        let tick = node.ticked.map(|ticked| {
            div()
                .id(("tick", row))
                .debug_selector({
                    let group = group.clone();
                    move || format!("{group}-tick")
                })
                .flex_none()
                .size(px(16.))
                .mr(px(6.))
                .rounded(px(3.))
                .border_1()
                .border_color(color(t, "checkbox.border"))
                .bg(color(t, "checkbox.background"))
                .flex()
                .items_center()
                .justify_center()
                .when(ticked, |d| {
                    d.child(icon(Icon::Check, px(12.), color(t, "checkbox.foreground")))
                })
                .on_click(cx.listener(move |wb, _, _, cx| {
                    cx.stop_propagation();
                    wb.tree_tick(view, &h_tick, cx)
                }))
        });
        let hover = color(t, "list.hoverBackground");
        let element = div()
            .id(group.clone())
            .group(group.clone())
            .debug_selector({
                let group = group.clone();
                move || group.to_string()
            })
            .h(px(l::LIST_ROW_HEIGHT))
            .mx(px(l::LIST_ROW_INSET))
            .pl(px(*depth as f32 * l::TREE_INDENT))
            .flex()
            .items_center()
            .whitespace_nowrap()
            .overflow_hidden()
            .rounded(px(l::LIST_ROW_RADIUS))
            .text_color(fg)
            .when(selected, |d| d.bg(back))
            .when(selected && focused, |d| {
                d.border_1().border_color(color(t, "list.focusOutline"))
            })
            .when(!selected, |d| d.hover(move |d| d.bg(hover)))
            .tooltip(move |_, cx| tip(about.clone(), cx))
            .on_click(cx.listener(move |wb, _: &ClickEvent, window, cx| {
                if let Some(tree) = wb.trees.all.get(view) {
                    window.focus(&tree.focus, cx);
                }
                wb.tree_open(view, &h_row, window, cx)
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |wb, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if let Some(tree) = wb.trees.all.get(view) {
                        window.focus(&tree.focus, cx);
                    }
                    wb.tree_menu(view, &h_menu, ev.position, window, cx)
                }),
            )
            .child(twistie)
            .children(tick)
            .children(drawn.map(|d| div().flex_none().mr(px(6.)).child(d)))
            .child(div().flex_none().child(node.label.clone()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .ml(px(6.))
                    .overflow_hidden()
                    .text_ellipsis()
                    .text_size(px(12.))
                    .text_color(if selected {
                        fg.opacity(0.8)
                    } else {
                        color(t, "descriptionForeground")
                    })
                    .children(node.description.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .when(!selected, |d| {
                        d.invisible().group_hover(group, |d| d.visible())
                    })
                    .children(inline),
            );
        Some(element.into_any_element())
    }

    /// What an empty view says.
    fn render_welcome(
        &self,
        view: &'static str,
        ctx: &ContextKeys,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = cx.theme();
        let texts = points(cx).map_or(Vec::new(), |p| p.welcome(view, ctx));
        let lines = texts.into_iter().flat_map(welcome_lines);
        let lines = lines.enumerate().map(|(n, line)| {
            if let [Piece::Link { label, target }] = &line[..] {
                let (target, hover) = (target.clone(), color(t, "button.hoverBackground"));
                return div()
                    .id((view, n))
                    .debug_selector(move || format!("{view}-welcome-{n}"))
                    .w_full()
                    .max_w(px(300.))
                    .h(px(26.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(l::LIST_ROW_RADIUS))
                    .bg(color(t, "button.background"))
                    .text_color(color(t, "button.foreground"))
                    .hover(move |d| d.bg(hover))
                    .child(label.clone())
                    .on_click(cx.listener(move |wb, _, window, cx| {
                        wb.open_extension_link(&target, window, cx)
                    }))
                    .into_any_element();
            }
            let pieces = line.into_iter().enumerate().map(|(m, piece)| match piece {
                Piece::Text(text) => div().child(text).into_any_element(),
                Piece::Link { label, target } => div()
                    .id(SharedString::from(format!("{view}-welcome-{n}-{m}")))
                    .text_color(color(t, "textLink.foreground"))
                    .cursor_pointer()
                    .hover(|d| d.underline())
                    .child(label)
                    .on_click(cx.listener(move |wb, _, window, cx| {
                        wb.open_extension_link(&target, window, cx)
                    }))
                    .into_any_element(),
            });
            let line = div().w_full().flex().flex_wrap().children(pieces);
            line.into_any_element()
        });
        div()
            .id(format!("{view}-welcome"))
            .debug_selector(move || format!("{view}-welcome"))
            .size_full()
            .overflow_y_scroll()
            .px(px(20.))
            .py(px(8.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .text_color(color(t, "sideBar.foreground"))
            .children(lines)
            .into_any_element()
    }

    /// A link in an extension's text: a command, or a page for the browser.
    pub(crate) fn open_extension_link(
        &mut self,
        target: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(command) = target.strip_prefix("command:") else {
            if target.starts_with("https://") || target.starts_with("http://") {
                cx.open_url(target);
            }
            return;
        };
        let (id, given) = command.split_once('?').unwrap_or((command, ""));
        let given = nv_lsp::document_link::decode(given).unwrap_or_default();
        let given = match serde_json::from_str(&given) {
            Ok(Value::Array(all)) => all,
            Ok(one) => vec![one],
            Err(_) => Vec::new(),
        };
        self.exthost_any_command(id, given, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn a_tree_keeps_what_is_open_through_a_new_list(cx: &mut gpui::TestAppContext) {
        let mut tree = cx.update(Tree::new);
        let item = |handle: &str, state: i64| json!({"handle": handle, "label": {"label": handle}, "collapsibleState": state});
        let rows = |tree: &Tree| -> Vec<String> {
            let row = |(h, d): &(String, usize)| format!("{}{h}", "-".repeat(*d));
            tree.rows.iter().map(row).collect()
        };
        let open = tree.take(None, &[item("a", 2), item("b", 1), item("c", 0)]);
        assert_eq!(open, ["a"], "what starts open is asked for");
        assert!(
            tree.take(Some("a"), &[item("a1", 0), item("a2", 0)])
                .is_empty()
        );
        assert_eq!(rows(&tree), ["a", "-a1", "-a2", "b", "c"]);
        tree.open.insert("a".into(), false);
        tree.open.insert("b".into(), true);
        tree.selected = Some("c".into());
        assert_eq!(tree.take(None, &[item("a", 2), item("b", 1)]), ["b"]);
        assert_eq!(rows(&tree), ["a", "b"]);
        assert_eq!(tree.selected, None, "the selected one is gone");
        tree.open.insert("a".into(), true);
        tree.lay_out();
        assert_eq!(rows(&tree), ["a", "-a1", "-a2", "b"]);
        assert_eq!(tree.parent("a2").as_deref(), Some("a"));
    }
}
