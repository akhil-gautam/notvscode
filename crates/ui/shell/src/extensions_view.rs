//! The Extensions view (`workbench.view.extensions`, Shift+Cmd+X): the installed extensions and
//! the store's, a search box over both.
use crate::{
    context_menus::{MenuTarget, Restore, pointer_anchor},
    extensions::Extensions,
    git_tab::draw::{one_line, tip},
    globals::ThemeExt,
    layout as l,
    search_view::{SidebarView, input_style},
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{
    AnyElement, ClickEvent, Context, Entity, FocusHandle, Focusable, FontWeight, KeyDownEvent,
    ScrollHandle, Window, div, img, prelude::*, px,
};
use nv_command::Args;
use nv_extensions::{ExtensionId, Found};
use nv_icons::{Icon, icon};
use nv_process::CancelToken;
use nv_widgets::{
    context_menu::Entry,
    text_input::{TextInput, TextInputEvent},
};
use std::{path::Path, sync::Arc, time::Duration};

pub const PLACEHOLDER: &str = "Search Extensions in Open VSX";
const INSTALLED: &str = "Installed";
const POPULAR: &str = "Popular";
const NOTHING: &str = "No extensions found.";
/// `@installed`: only what is on this computer.
const LOCAL: &str = "@installed";
/// The pause after typing before the store is asked (`SearchDelay`).
const PAUSE: Duration = Duration::from_millis(500);
/// A row of the list (`.extension-list-item`, 72) and its picture (42).
const ROW: f32 = 72.;
const PICTURE: f32 = 42.;

#[derive(Default)]
enum Answer {
    /// The store was not asked yet.
    #[default]
    None,
    Waiting,
    Here(Vec<Found>),
    Failed(String),
}

pub struct ExtensionsView {
    pub query: Entity<TextInput>,
    answer: Answer,
    /// What `answer` is for.
    asked: Option<String>,
    epoch: u64,
    cancel: CancelToken,
    selected: Option<ExtensionId>,
    installed_open: bool,
    popular_open: bool,
    pub(crate) focus: FocusHandle,
    scroll: ScrollHandle,
    _subscriptions: Vec<gpui::Subscription>,
}

/// One extension as the list shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: ExtensionId,
    pub title: String,
    pub about: String,
    pub version: String,
    pub(crate) downloads: Option<u64>,
    pub(crate) rating: Option<f64>,
    pub(crate) verified: bool,
    pub(crate) deprecated: bool,
    pub(crate) picture: Option<Arc<Path>>,
    pub state: State,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Available,
    Busy,
    Installed { on: bool, newer: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// A section's title, how many it holds, and whether it is open.
    Title(&'static str, usize, bool),
    Item(Box<Item>),
    Message(String),
}

/// `12.3M`, `367K`, `940`.
pub(crate) fn short(n: u64) -> String {
    let in_units = |unit: u64, name: &str| {
        let tenths = n / (unit / 10);
        match tenths {
            t if t >= 100 || t % 10 == 0 => format!("{}{name}", t / 10),
            t => format!("{}.{}{name}", t / 10, t % 10),
        }
    };
    match n {
        1_000_000.. => in_units(1_000_000, "M"),
        1_000.. => in_units(1_000, "K"),
        _ => n.to_string(),
    }
}

fn found_item(f: &Found, all: &Extensions) -> Item {
    let here = all.find(&f.id);
    let newer = all.newer(&f.id).is_some();
    Item {
        id: f.id.clone(),
        title: f.display_name.clone(),
        about: f.description.clone(),
        version: here.map_or(f.version.clone(), |e| e.manifest.version.to_string()),
        downloads: Some(f.downloads),
        rating: f.rating,
        verified: f.verified,
        deprecated: f.deprecated,
        picture: f.icon.as_ref().and_then(|u| all.face(u)),
        state: match here {
            _ if all.is_busy(&f.id) => State::Busy,
            Some(e) => State::Installed {
                on: e.enabled,
                newer,
            },
            None => State::Available,
        },
    }
}

fn installed_items(all: &Extensions, words: &str) -> Vec<Item> {
    let words = words.to_lowercase();
    let fits = |e: &&nv_extensions::Installed| {
        let m = &e.manifest;
        let text = format!("{} {} {}", m.display_name, m.id, m.description).to_lowercase();
        words.split_whitespace().all(|w| text.contains(w))
    };
    let all_here = all.installed().iter().filter(fits);
    all_here.map(|e| installed_item(e, all)).collect()
}

fn installed_item(e: &nv_extensions::Installed, all: &Extensions) -> Item {
    let m = &e.manifest;
    Item {
        id: m.id.clone(),
        title: m.display_name.clone(),
        about: m.description.clone(),
        version: m.version.to_string(),
        downloads: None,
        rating: None,
        verified: false,
        deprecated: false,
        picture: m.icon.as_ref().map(|i| Arc::from(e.folder.join(i))),
        state: match all.is_busy(&m.id) {
            true => State::Busy,
            false => State::Installed {
                on: e.enabled,
                newer: all.newer(&m.id).is_some(),
            },
        },
    }
}

/// An installed extension as it is now.
pub(crate) fn item_of(id: &ExtensionId, all: &Extensions) -> Option<Item> {
    all.find(id).map(|e| installed_item(e, all))
}

impl ExtensionsView {
    fn rows(&self, text: &str, all: &Extensions) -> Vec<Row> {
        let mut rows = Vec::new();
        let add = |rows: &mut Vec<Row>, items: Vec<Item>| {
            rows.extend(items.into_iter().map(|i| Row::Item(Box::new(i))));
        };
        let text = text.trim();
        if let Some(words) = text.strip_prefix(LOCAL) {
            add(&mut rows, installed_items(all, words));
            if rows.is_empty() {
                rows.push(Row::Message(NOTHING.into()));
            }
            return rows;
        }
        let mut store_open = true;
        if text.is_empty() {
            let items = installed_items(all, "");
            if !items.is_empty() {
                rows.push(Row::Title(INSTALLED, items.len(), self.installed_open));
                if self.installed_open {
                    add(&mut rows, items);
                }
            }
            store_open = self.popular_open;
            let count = match &self.answer {
                Answer::Here(found) => found.len(),
                _ => 0,
            };
            rows.push(Row::Title(POPULAR, count, store_open));
        }
        match &self.answer {
            _ if !store_open => {}
            Answer::None | Answer::Waiting => {}
            Answer::Failed(why) => rows.push(Row::Message(why.clone())),
            Answer::Here(found) if found.is_empty() => rows.push(Row::Message(NOTHING.into())),
            Answer::Here(found) => {
                let items = found.iter().map(|f| found_item(f, all)).collect();
                add(&mut rows, items);
            }
        }
        rows
    }
}

impl Workbench {
    fn ensure_extensions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.extensions.is_some() {
            return;
        }
        let query = crate::theme_ext::themed_input(PLACEHOLDER, input_style, cx);
        let focus = cx.focus_handle();
        let subscriptions = vec![
            cx.subscribe(&query, |wb, _, ev: &TextInputEvent, cx| {
                if *ev == TextInputEvent::Changed {
                    wb.ask_extension_store(PAUSE, cx);
                }
            }),
            cx.observe_global::<Extensions>(|_, cx| cx.notify()),
            cx.on_focus(&focus, window, |_, _, cx| cx.notify()),
            cx.on_blur(&focus, window, |_, _, cx| cx.notify()),
        ];
        self.extensions = Some(ExtensionsView {
            query,
            answer: Answer::None,
            asked: None,
            epoch: 0,
            cancel: CancelToken::new(),
            selected: None,
            installed_open: true,
            popular_open: true,
            focus,
            scroll: ScrollHandle::new(),
            _subscriptions: subscriptions,
        });
    }

    /// `workbench.view.extensions`: show the view and focus its search box.
    pub fn show_extensions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !cx.has_global::<Extensions>() {
            self.show_sidebar_view(SidebarView::Extensions, window, cx);
            return;
        }
        self.ensure_extensions(window, cx);
        self.sidebar_visible = true;
        self.sidebar_view = SidebarView::Extensions;
        if let Some(v) = &self.extensions {
            let q = v.query.clone();
            window.focus(&q.focus_handle(cx), cx);
            q.update(cx, |i, cx| i.select_all(cx));
        }
        self.ask_extension_store(Duration::ZERO, cx);
        self.look_for_extension_updates(false, cx);
        cx.notify();
    }

    /// Shows the view with `text` in its search box, and asks for that.
    pub(crate) fn search_extensions(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_extensions(window, cx);
        if let Some(v) = &self.extensions {
            v.query.clone().update(cx, |i, cx| i.set_text(text, cx));
        }
        self.show_extensions(window, cx);
    }

    /// Asks the store for what the box says, after `pause`; only the last question counts.
    fn ask_extension_store(&mut self, pause: Duration, cx: &mut Context<Self>) {
        let Some(v) = &mut self.extensions else {
            return;
        };
        let text = v.query.read(cx).text().trim().to_string();
        cx.notify();
        let failed = matches!(v.answer, Answer::Failed(_));
        if text.starts_with(LOCAL) || (v.asked.as_deref() == Some(&*text) && !failed) {
            return;
        }
        let Some(gallery) = cx.try_global::<Extensions>().map(Extensions::gallery) else {
            return;
        };
        v.cancel.cancel();
        v.cancel = CancelToken::new();
        v.epoch += 1;
        v.asked = Some(text.clone());
        v.answer = Answer::Waiting;
        let (epoch, cancel, window) = (v.epoch, v.cancel.clone(), self.window);
        cx.spawn(async move |this, cx| {
            if !pause.is_zero() {
                cx.background_executor().timer(pause).await;
            }
            // Typed on since: the next question is on its way.
            if cancel.is_cancelled() {
                return;
            }
            let found = cx
                .background_executor()
                .spawn(async move { gallery.search(&text, 0, &cancel) })
                .await;
            nv_widgets::busy::update_when_free(window, &this, cx, |wb, cx| {
                let Some(v) = wb.extensions.as_mut().filter(|v| v.epoch == epoch) else {
                    return;
                };
                let mut pictures = Vec::new();
                v.answer = match found {
                    Ok(found) => {
                        pictures.extend(found.iter().filter_map(|f| f.icon.clone()));
                        Answer::Here(found)
                    }
                    Err(e) => Answer::Failed(e.to_string()),
                };
                v.scroll.set_offset(gpui::Point::default());
                wb.want_extension_pictures(pictures, cx);
                cx.notify();
            })
            .await;
        })
        .detach();
    }

    /// What the view lists now.
    pub fn extension_rows(&self, cx: &gpui::App) -> Vec<Row> {
        match (&self.extensions, cx.try_global::<Extensions>()) {
            (Some(v), Some(all)) => v.rows(v.query.read(cx).text(), all),
            _ => Vec::new(),
        }
    }

    pub fn extensions_view(&self) -> Option<&ExtensionsView> {
        self.extensions.as_ref()
    }

    /// The palette's conditions for the store and for a place to install to.
    pub(crate) fn write_extensions_context(
        &self,
        keys: &mut nv_keymap::ContextKeys,
        cx: &gpui::App,
    ) {
        let any = cx.has_global::<Extensions>();
        keys.set_bool("hasGallery", any);
        keys.set_bool("hasLocalServer", any);
    }

    fn selected_extension(&self) -> Option<ExtensionId> {
        self.extensions.as_ref()?.selected.clone()
    }

    fn select_extension(&mut self, id: ExtensionId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(v) = &mut self.extensions {
            v.selected = Some(id);
            window.focus(&v.focus, cx);
            cx.notify();
        }
    }

    fn toggle_extension_section(&mut self, title: &str, cx: &mut Context<Self>) {
        if let Some(v) = &mut self.extensions {
            let open = if title == INSTALLED {
                &mut v.installed_open
            } else {
                &mut v.popular_open
            };
            *open = !*open;
            cx.notify();
        }
    }

    fn on_extensions_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ev.keystroke.modifiers.modified() {
            return;
        }
        let rows = self.extension_rows(cx);
        let Some(v) = &mut self.extensions else {
            return;
        };
        let in_box = v.query.focus_handle(cx).is_focused(window);
        let items: Vec<(usize, &ExtensionId)> = rows
            .iter()
            .enumerate()
            .filter_map(|(ix, r)| match r {
                Row::Item(i) => Some((ix, &i.id)),
                _ => None,
            })
            .collect();
        let at = items
            .iter()
            .position(|(_, id)| Some(*id) == v.selected.as_ref());
        let to = match (ev.keystroke.key.as_str(), at) {
            ("down", _) if in_box => Some(0),
            ("down", Some(i)) => Some((i + 1).min(items.len().saturating_sub(1))),
            ("down", None) => Some(0),
            // Up from the first row goes back to the box.
            ("up", Some(0) | None) if !in_box => {
                window.focus(&v.query.focus_handle(cx), cx);
                cx.stop_propagation();
                return;
            }
            ("up", Some(i)) if !in_box => Some(i - 1),
            ("enter", Some(_)) if !in_box => None,
            _ => return,
        };
        if let ("enter", Some(i), false) = (ev.keystroke.key.as_str(), at, in_box) {
            let row = rows.get(items[i].0).cloned();
            if let Some(Row::Item(item)) = row {
                self.open_extension_page(*item, false, window, cx);
            }
            cx.stop_propagation();
            return;
        }
        let Some((ix, id)) = to.and_then(|i| items.get(i)) else {
            return;
        };
        v.scroll.scroll_to_item(*ix);
        self.select_extension((*id).clone(), window, cx);
        cx.stop_propagation();
    }

    /// The gear of an installed extension, or a right click.
    fn show_extension_menu(
        &mut self,
        item: &Item,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_extension(item.id.clone(), window, cx);
        let entry = |id: &'static str, label: &str| Entry::item(id, label);
        let mut entries = match item.state {
            State::Busy => return,
            State::Available => vec![entry(INSTALL, "Install")],
            State::Installed { on, newer } => {
                let mut list = Vec::new();
                if newer {
                    list.push(entry(INSTALL, "Update"));
                    list.push(Entry::Separator);
                }
                list.push(match on {
                    true => entry(DISABLE, "Disable"),
                    false => entry(ENABLE, "Enable"),
                });
                list.push(entry(UNINSTALL, "Uninstall"));
                list
            }
        };
        entries.push(Entry::Separator);
        entries.push(entry(COPY_ID, "Copy Extension ID"));
        self.present_context_menu(
            entries,
            pointer_anchor(position),
            Args::none(),
            Restore::Previous,
            MenuTarget::Global,
            window,
            cx,
        );
    }

    pub(crate) fn render_extensions_actions(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = cx.theme();
        if !cx.has_global::<Extensions>() {
            return Vec::new();
        }
        [
            (UPDATES, Icon::Refresh, "Check for Extension Updates"),
            (FROM_FILE, Icon::CloudDownload, "Install from VSIX..."),
        ]
        .into_iter()
        .map(|(id, i, label)| {
            let button = div()
                .id(id)
                .debug_selector(move || id.to_string())
                .size(px(l::TOOLBAR_BUTTON))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(l::LIST_ROW_RADIUS))
                .hover(|d| d.bg(color(t, "toolbar.hoverBackground")))
                .on_click(cx.listener(move |wb, _, window, cx| wb.run_command(id, window, cx)))
                .child(icon(i, px(16.), color(t, "icon.foreground")));
            tip(button, label).into_any_element()
        })
        .collect()
    }

    pub(crate) fn render_extensions(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let Some(v) = self.extensions.as_ref() else {
            let message = SidebarView::Extensions.unavailable_message();
            return self
                .render_unavailable(message.unwrap_or_default(), cx)
                .into_any_element();
        };
        let t = cx.theme();
        let in_box = v.query.focus_handle(cx).is_focused(window);
        let search = div()
            .debug_selector(|| "extensions-search".into())
            .flex_none()
            .mx(px(12.))
            .mb(px(8.))
            .h(px(l::FIND_INPUT_HEIGHT))
            .px(px(l::FIND_INPUT_PADDING))
            .flex()
            .items_center()
            .rounded(px(l::FIND_INPUT_RADIUS))
            .bg(color(t, "input.background"))
            .border_1()
            .border_color(color(
                t,
                if in_box {
                    "focusBorder"
                } else {
                    "input.border"
                },
            ))
            .child(div().flex_1().min_w_0().child(v.query.clone()));
        let waiting = matches!(v.answer, Answer::Waiting);
        let bar = div().flex_none().h(px(2.)).when(waiting, |d| {
            d.debug_selector(|| "extensions-waiting".into())
                .bg(color(t, "progressBar.background"))
        });
        let focused = v.focus.is_focused(window);
        let rows = self.extension_rows(cx).into_iter().enumerate();
        let rows: Vec<AnyElement> = rows
            .map(|(ix, row)| match row {
                Row::Title(title, count, open) => {
                    self.render_extension_title(title, count, open, cx)
                }
                Row::Item(item) => self.render_extension(ix, *item, focused, cx),
                Row::Message(text) => div()
                    .debug_selector(|| "extensions-message".into())
                    .px(px(20.))
                    .py(px(8.))
                    .text_color(color(t, "descriptionForeground"))
                    .child(text)
                    .into_any_element(),
            })
            .collect();
        div()
            .id("extensions-view")
            .debug_selector(|| "extensions-view".into())
            .on_key_down(
                cx.listener(|wb, ev: &KeyDownEvent, window, cx| {
                    wb.on_extensions_key(ev, window, cx)
                }),
            )
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(search)
            .child(bar)
            .child(
                div()
                    .id("extensions-list")
                    .track_focus(&v.focus)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&v.scroll)
                    .children(rows),
            )
            .into_any_element()
    }

    fn render_extension_title(
        &self,
        title: &'static str,
        count: usize,
        open: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = cx.theme();
        let chevron = if open {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        };
        div()
            .id(title)
            .debug_selector(move || format!("extensions-title-{title}"))
            .flex_none()
            .h(px(l::LIST_ROW_HEIGHT))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(4.))
            .text_size(px(11.))
            .font_weight(FontWeight::BOLD)
            .text_color(color(t, "sideBarSectionHeader.foreground"))
            .on_click(cx.listener(move |wb, _, _, cx| wb.toggle_extension_section(title, cx)))
            .child(icon(chevron, px(16.), color(t, "icon.foreground")))
            .child(div().flex_1().child(title))
            .when(count > 0, |d| {
                d.child(
                    div()
                        .px(px(6.))
                        .rounded_full()
                        .bg(color(t, "badge.background"))
                        .text_color(color(t, "badge.foreground"))
                        .font_weight(FontWeight::NORMAL)
                        .child(count.to_string()),
                )
            })
            .into_any_element()
    }

    fn render_extension(
        &self,
        ix: usize,
        item: Item,
        focused: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = cx.theme();
        let selected = self.extensions.as_ref().and_then(|v| v.selected.as_ref()) == Some(&item.id);
        let (bg, fg) = match (selected, focused) {
            (true, true) => (
                Some("list.activeSelectionBackground"),
                "list.activeSelectionForeground",
            ),
            (true, false) => (
                Some("list.inactiveSelectionBackground"),
                "list.inactiveSelectionForeground",
            ),
            _ => (None, "sideBar.foreground"),
        };
        let fg = color(t, fg);
        let quiet = if selected && focused {
            fg
        } else {
            color(t, "descriptionForeground")
        };
        let held = self.held_back(&item.id, cx);
        let off = held || matches!(item.state, State::Installed { on: false, .. });
        // The picture lies over a letter, which shows while it loads and where there is none.
        let letter = item.title.chars().next().unwrap_or('?').to_uppercase();
        let picture = div()
            .relative()
            .flex_none()
            .size(px(PICTURE))
            .rounded(px(6.))
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .when(item.picture.is_none(), |d| {
                d.bg(color(t, "badge.background"))
                    .text_color(color(t, "badge.foreground"))
                    .text_size(px(18.))
                    .child(letter.to_string())
            })
            .children(item.picture.clone().map(|p| img(p).size(px(PICTURE))));
        let small = |i: Icon| icon(i, px(12.), quiet);
        let counts = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(3.))
            .text_size(px(11.))
            .text_color(quiet)
            .children(item.downloads.map(|n| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(small(Icon::CloudDownload))
                    .child(short(n))
            }))
            .children(item.rating.map(|r| {
                div()
                    .ml(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(small(Icon::StarFull))
                    .child(format!("{r:.1}"))
            }));
        let title = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                one_line()
                    .font_weight(FontWeight::BOLD)
                    .when(item.deprecated, |d| d.line_through())
                    .child(item.title.clone()),
            )
            .when(off, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(px(11.))
                        .text_color(quiet)
                        .child(if held { "(Restricted)" } else { "(Disabled)" }),
                )
            })
            .child(div().flex_1())
            .child(counts);
        let about = one_line().child(item.about.clone());
        let who = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(4.))
            .when(item.verified, |d| {
                d.child(icon(
                    Icon::VerifiedFilled,
                    px(12.),
                    color(t, "extensionIcon.verifiedForeground"),
                ))
            })
            .child(
                one_line()
                    .text_size(px(12.))
                    .text_color(quiet)
                    .child(format!("{}  {}", item.id.publisher(), item.version)),
            );
        let id = item.id.clone();
        let action = match item.state {
            State::Available => Some(("Install", "extension-install")),
            State::Installed { newer: true, .. } => Some(("Update", "extension-update")),
            State::Busy => Some(("Cancel", "extension-cancel")),
            State::Installed { .. } => None,
        };
        let busy = item.state == State::Busy;
        let button = action.map(|(label, selector)| {
            let id = id.clone();
            div()
                .id((selector, ix))
                .debug_selector(move || format!("{selector}-{ix}"))
                .flex_none()
                .h(px(20.))
                .px(px(8.))
                .flex()
                .items_center()
                .rounded(px(4.))
                .text_size(px(11.))
                .bg(color(t, "extensionButton.prominentBackground"))
                .text_color(color(t, "extensionButton.prominentForeground"))
                .hover(|d| d.bg(color(t, "extensionButton.prominentHoverBackground")))
                .on_click(cx.listener(move |wb, _, window, cx| {
                    cx.stop_propagation();
                    match busy {
                        true => wb.cancel_extension(&id, cx),
                        false => wb.install_extension(id.clone(), window, cx),
                    }
                }))
                .child(label)
        });
        let gear = matches!(item.state, State::Installed { .. }).then(|| {
            let of = item.clone();
            tip(
                div()
                    .id(("extension-gear", ix))
                    .debug_selector(move || format!("extension-gear-{ix}"))
                    .flex_none()
                    .size(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .hover(|d| d.bg(color(t, "toolbar.hoverBackground")))
                    .on_click(cx.listener(move |wb, ev: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        wb.show_extension_menu(&of, ev.position(), window, cx)
                    })),
                "Manage",
            )
            .child(icon(Icon::SettingsGear, px(14.), quiet))
        });
        let (of, shown) = (item.clone(), item.clone());
        div()
            .id(("extension-row", ix))
            .debug_selector(move || format!("extension-row-{ix}"))
            .flex_none()
            .h(px(ROW))
            .mx(px(l::LIST_ROW_INSET))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(px(l::LIST_ROW_RADIUS))
            .text_color(fg)
            .when_some(bg, |d, bg| d.bg(color(t, bg)))
            .when(!selected, |d| {
                d.hover(|d| d.bg(color(t, "list.hoverBackground")))
            })
            .on_click(cx.listener(move |wb, ev: &ClickEvent, window, cx| {
                wb.select_extension(id.clone(), window, cx);
                let keep = ev.click_count() < 2;
                wb.open_extension_page(shown.clone(), keep, window, cx);
            }))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |wb, ev: &gpui::MouseDownEvent, window, cx| {
                    wb.show_extension_menu(&of, ev.position, window, cx)
                }),
            )
            .child(picture.when(off, |d| d.opacity(0.5)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(title)
                    .child(about)
                    .child(
                        div()
                            .h(px(20.))
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(who)
                            .children(button)
                            .children(gear),
                    ),
            )
            .into_any_element()
    }
}

const INSTALL: &str = "notvscode.extensions.install";
const UNINSTALL: &str = "notvscode.extensions.uninstall";
const ENABLE: &str = "notvscode.extensions.enable";
const DISABLE: &str = "notvscode.extensions.disable";
const COPY_ID: &str = "workbench.extensions.action.copyExtensionId";
const UPDATES: &str = "workbench.extensions.action.checkForUpdates";
const FROM_FILE: &str = "workbench.extensions.action.installVSIX";

pub(crate) fn register_extension_commands(
    reg: &mut nv_command::Registry<crate::globals::AppHandler>,
) {
    use crate::commands::register_on_workbench;
    type Run = fn(&mut Workbench, &mut Window, &mut Context<Workbench>);
    fn on_selected(
        wb: &mut Workbench,
        window: &mut Window,
        cx: &mut Context<Workbench>,
        run: fn(&mut Workbench, ExtensionId, &mut Window, &mut Context<Workbench>),
    ) {
        if let Some(id) = wb.selected_extension() {
            run(wb, id, window, cx);
        }
    }
    let commands: [(&'static str, &'static str, Run); 8] = [
        (
            "workbench.view.extensions",
            "Show Extensions",
            Workbench::show_extensions,
        ),
        (INSTALL, "Install", |wb, window, cx| {
            on_selected(wb, window, cx, Workbench::install_extension)
        }),
        (UNINSTALL, "Uninstall", |wb, window, cx| {
            on_selected(wb, window, cx, Workbench::uninstall_extension)
        }),
        (ENABLE, "Enable", |wb, window, cx| {
            on_selected(wb, window, cx, |wb, id, window, cx| {
                wb.enable_extension(id, true, window, cx)
            })
        }),
        (DISABLE, "Disable", |wb, window, cx| {
            on_selected(wb, window, cx, |wb, id, window, cx| {
                wb.enable_extension(id, false, window, cx)
            })
        }),
        (COPY_ID, "Copy Extension ID", |wb, window, cx| {
            on_selected(wb, window, cx, |_, id, _, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(id.to_string()))
            })
        }),
        (UPDATES, "Check for Extension Updates", |wb, window, cx| {
            wb.show_extensions(window, cx);
            wb.look_for_extension_updates(true, cx);
        }),
        (FROM_FILE, "Install from VSIX...", |wb, window, cx| {
            wb.install_extension_file(window, cx)
        }),
    ];
    for (id, title, run) in commands {
        let category = if id == "workbench.view.extensions" {
            "View"
        } else {
            "Extensions"
        };
        register_on_workbench(reg, id, title, Some(category), run);
    }
}
