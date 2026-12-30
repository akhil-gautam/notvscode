//! The Settings editor (VS Code's `SettingsEditor2`, id `workbench.editor.settings2`): a pinned
//! tab with a search box, the User / Workspace switcher, a table of contents and the settings
//! as a virtualised list of rows.
//!
//! The data is [`nv_settings::editor_model`] (queries, rows, TOC); this module draws it and
//! writes changes through [`Workbench::edit_settings`], so `settings.json`, the editor and the
//! effects always agree: a control never holds a value of its own, the file is read back.
//! Every measure is a constant of [`metrics`] checked against the rules of
//! `workbench.desktop.main.css` (`tests/fixtures/css/settings-editor.txt`).
use crate::{
    globals::ThemeExt,
    settings::Change,
    settings_commands::DirtyPolicy,
    theme_ext::{color, hsla_of},
    workbench::Workbench,
};
use gpui::{
    AnyElement, AnyWindowHandle, App, Context, Entity, FocusHandle, Focusable, FontWeight,
    HighlightStyle, InteractiveText, IntoElement, ListAlignment, ListOffset, ListState, Render,
    StyledText, Subscription, WeakEntity, Window, deferred, div, list, prelude::*, px,
};
use nv_icons::{Icon, icon};
use nv_settings::{
    SettingsStore,
    editor_model::{Query, Row, Scope, SettingsModel, TocNode, group_path, parse_query},
    schema::{self, SettingSpec, SettingType},
};
use nv_widgets::{TextInput, TextInputEvent, TextInputStyle};
use serde_json::Value;
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap},
    ops::Range,
    rc::Rc,
    time::Duration,
};

/// `.settings-editor ...` of `workbench.desktop.main.css`, the numbers the rules give.
pub mod metrics {
    /// `.settings-editor{max-width:1400px}`, also the header's and a row's.
    pub const MAX_WIDTH: f32 = 1400.0;
    /// `.settings-header{margin:11px auto auto; padding-top:3px; padding-left/right:24px}`.
    pub const HEADER_MARGIN_TOP: f32 = 11.0;
    pub const HEADER_PADDING_TOP: f32 = 3.0;
    pub const HEADER_PADDING_X: f32 = 24.0;
    /// `.settings-count-widget{margin-right:3px}`.
    pub const COUNT_MARGIN_RIGHT: f32 = 3.0;
    /// `.settings-header-controls{border-bottom:solid 1px; margin-top:10px}`.
    pub const CONTROLS_MARGIN_TOP: f32 = 10.0;
    /// `.settings-tabs-widget .action-label{font-size:13px; padding:7px 8px 6.5px}`.
    pub const TAB_FONT_SIZE: f32 = 13.0;
    pub const TAB_PADDING: (f32, f32, f32) = (7.0, 8.0, 6.5);
    /// `.settings-body>.monaco-split-view2{margin-top:14px}`.
    pub const BODY_MARGIN_TOP: f32 = 14.0;
    /// `.no-results-message{margin:20px auto auto; padding-left/right:24px}`.
    pub const NO_RESULTS_MARGIN_TOP: f32 = 20.0;
    pub const NO_RESULTS_PADDING_X: f32 = 24.0;
    /// `.settings-toc-wrapper{padding-left:24px}`; the width is `TOC_RESET_WIDTH` of the class.
    pub const TOC_PADDING_LEFT: f32 = 24.0;
    pub const TOC_WIDTH: f32 = 200.0;
    /// `.settings-toc-entry{line-height:22px}`.
    pub const TOC_ROW_LINE_HEIGHT: f32 = 22.0;
    /// `.monaco-tl-contents{padding-left/right:24px}`.
    pub const ROW_PADDING_X: f32 = 24.0;
    /// `.monaco-list-row{line-height:1.4em}`.
    pub const ROW_LINE_HEIGHT_EM: f32 = 1.4;
    /// `.setting-item-contents{padding:12px 14px 18px}`; bool and list rows `padding-bottom:26px`.
    pub const ITEM_PADDING: (f32, f32, f32) = (12.0, 14.0, 18.0);
    pub const BOOL_PADDING_BOTTOM: f32 = 26.0;
    /// `.setting-item-modified-indicator{left:5px; top:15px; bottom:18px; border-left-width:2px}`.
    pub const MODIFIED_BAR_LEFT: f32 = 5.0;
    pub const MODIFIED_BAR_TOP: f32 = 15.0;
    pub const MODIFIED_BAR_BOTTOM: f32 = 18.0;
    pub const MODIFIED_BAR_WIDTH: f32 = 2.0;
    /// `.setting-toolbar-container{position:absolute; left:-22px; top:8px; width:22px; height:22px}`.
    pub const TOOLBAR_LEFT: f32 = -22.0;
    pub const TOOLBAR_TOP: f32 = 8.0;
    pub const TOOLBAR_SIZE: f32 = 22.0;
    /// `.setting-item-label{margin-right:7px}`.
    pub const LABEL_MARGIN_RIGHT: f32 = 7.0;
    /// `.setting-item-value{margin-top:9px}`.
    pub const VALUE_MARGIN_TOP: f32 = 9.0;
    /// `.setting-value-checkbox{height:18px; width:18px; margin-right:9px}`.
    pub const CHECKBOX_SIZE: f32 = 18.0;
    pub const CHECKBOX_MARGIN_RIGHT: f32 = 9.0;
    /// `.setting-item-enum ... select{width:320px}`, `.monaco-select-box{height:26px}`.
    pub const SELECT_WIDTH: f32 = 320.0;
    pub const SELECT_HEIGHT: f32 = 26.0;
    /// `.setting-item-text .setting-item-control{width:420px}`, number `min-width:200px`.
    pub const TEXT_WIDTH: f32 = 420.0;
    pub const NUMBER_MIN_WIDTH: f32 = 200.0;
    /// `.setting-item-validation-message{padding:5px}`.
    pub const VALIDATION_PADDING: f32 = 5.0;
    /// `.settings-group-title-label{padding:10px 10px 10px 15px}`, level 1..3 font sizes.
    pub const GROUP_TITLE_PADDING: (f32, f32, f32, f32) = (10.0, 10.0, 10.0, 15.0);
    pub const GROUP_TITLE_FONT_SIZES: [f32; 3] = [26.0, 22.0, 18.0];
    /// `settingsEditor2.ts`: `SEARCH_DEBOUNCE`, `SETTING_UPDATE_SLOW_DEBOUNCE` (ms),
    /// `NARROW_TOTAL_WIDTH = TOC_RESET_WIDTH + EDITOR_MIN_WIDTH`.
    pub const SEARCH_DEBOUNCE_MS: u64 = 200;
    pub const SLOW_UPDATE_DEBOUNCE_MS: u64 = 1000;
    pub const NARROW_TOTAL_WIDTH: f32 = 200.0 + 500.0;
}

/// The bundle's nls strings, verbatim.
pub mod strings {
    pub const SEARCH_PLACEHOLDER: &str = "Search settings"; // nls 21464
    pub const CLEAR_FILTERS: &str = "Clear Filters"; // nls 21454
    pub const TAB_USER: &str = "User"; // nls 21450
    pub const TAB_WORKSPACE: &str = "Workspace"; // nls 21452
    pub const SWITCHER: &str = "Settings Switcher"; // nls 21449
    pub const RESET: &str = "Reset Setting"; // nls 21605
    pub const EDIT_IN_JSON: &str = "Edit in settings.json"; // nls 21600
    pub const COPY_ID: &str = "Copy Setting ID"; // nls 21598
    pub const COPY_JSON: &str = "Copy Setting as JSON"; // nls 21596
    pub const COPY_URL: &str = "Copy Setting as URL"; // nls 21597
    pub const MODIFIED_IN: &str = "Modified in"; // nls 21482
    pub const ALSO_MODIFIED_IN: &str = "Also modified in"; // nls 21476
    pub const MODIFIED_ELSEWHERE: &str = "Modified elsewhere"; // nls 21481
    pub const ALSO_MODIFIED_ELSEWHERE: &str = "Also modified elsewhere"; // nls 21475
    pub const REQUIRES_TRUST: &str = "Requires workspace trust"; // nls 21508
    pub const VALIDATION_ERROR: &str = "Validation Error."; // nls 21614
    pub const NOT_A_NUMBER: &str = "Value must be a number."; // nls 26631
    pub const NOT_AN_INTEGER: &str = "Value must be an integer."; // nls 26630
    pub fn at_least(n: f64) -> String {
        format!("Value must be greater than or equal to {n}.") // nls 26635
    }
    pub fn at_most(n: f64) -> String {
        format!("Value must be less than or equal to {n}.") // nls 26633
    }
    /// The URL `Copy Setting as URL` puts on the clipboard (VS Code's `vscode://settings/<key>`).
    pub fn setting_url(key: &str) -> String {
        format!("notvscode://settings/{key}")
    }
}

/// One row of the settings list: a group title or a setting.
#[derive(Clone)]
pub enum Item {
    Group {
        id: String,
        label: String,
        /// 1 for a top group, 2 and 3 below it.
        level: usize,
    },
    Setting(Box<Row>),
}

impl Item {
    fn group_id(&self) -> &str {
        match self {
            Item::Group { id, .. } => id,
            Item::Setting(row) => &row.group,
        }
    }
}

/// A TOC line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TocRow {
    pub id: String,
    pub label: String,
    pub depth: usize,
    pub count: usize,
}

fn flatten_toc(nodes: &[TocNode], depth: usize, out: &mut Vec<TocRow>) {
    for n in nodes {
        out.push(TocRow {
            id: n.id.clone(),
            label: n.label.clone(),
            depth,
            count: n.count,
        });
        flatten_toc(&n.children, depth + 1, out);
    }
}

/// The list's rows for `rows`: with a query, the matches alone (VS Code's search mode); else
/// the groups' titles with their settings. Also each group's first item.
pub fn build_items(rows: Vec<Row>, search: bool) -> (Vec<Item>, HashMap<String, usize>) {
    let mut items = Vec::with_capacity(rows.len() + 32);
    let mut first: HashMap<String, usize> = HashMap::new();
    let mut open: Vec<String> = Vec::new();
    for row in rows {
        if search {
            for (id, _) in group_path(&row.group) {
                first.entry(id).or_insert(items.len());
            }
        } else {
            let path = group_path(&row.group);
            let keep = open
                .iter()
                .zip(&path)
                .take_while(|(a, (b, _))| *a == b)
                .count();
            open.truncate(keep);
            for (level, (id, label)) in path.iter().enumerate().skip(keep) {
                first.entry(id.clone()).or_insert(items.len());
                items.push(Item::Group {
                    id: id.clone(),
                    label: label.clone(),
                    level: (level + 1).min(3),
                });
                open.push(id.clone());
            }
        }
        items.push(Item::Setting(Box::new(row)));
    }
    (items, first)
}

/// What a link in a description does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Link {
    Url(String),
    Command(String),
    /// `#some.setting#`: scroll to that setting.
    Setting(String),
}

/// The plain text of a description, its link ranges and its code ranges.
pub type Description = (String, Vec<(Range<usize>, Link)>, Vec<Range<usize>>);

/// A markdown description as plain text, its link ranges and its code ranges: `[a](b)` links,
/// `` `code` ``, `**bold**` (markers dropped) and `#setting.id#` references.
pub fn parse_description(markdown: &str) -> Description {
    let chars: Vec<char> = markdown.chars().collect();
    let mut text = String::new();
    let mut links = Vec::new();
    let mut code = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '`' => {
                if let Some(end) = chars[i + 1..].iter().position(|&x| x == '`') {
                    let start = text.len();
                    text.extend(&chars[i + 1..i + 1 + end]);
                    code.push(start..text.len());
                    i += end + 2;
                    continue;
                }
            }
            '[' => {
                let rest: String = chars[i..].iter().collect();
                if let Some(close) = rest.find("](")
                    && let Some(end) = rest[close..].find(')')
                {
                    let label = &rest[1..close];
                    let target = &rest[close + 2..close + end];
                    let start = text.len();
                    text.push_str(label);
                    let link = match target.strip_prefix("command:") {
                        Some(cmd) => {
                            Link::Command(cmd.split('?').next().unwrap_or(cmd).to_string())
                        }
                        None => Link::Url(target.to_string()),
                    };
                    links.push((start..text.len(), link));
                    i += rest[..close + end + 1].chars().count();
                    continue;
                }
            }
            '*' if chars.get(i + 1) == Some(&'*') => {
                i += 2;
                continue;
            }
            '#' => {
                if let Some(end) = chars[i + 1..].iter().position(|&x| x == '#') {
                    let key: String = chars[i + 1..i + 1 + end].iter().collect();
                    if key.contains('.') && schema::get(&key).is_some() {
                        let (category, label) = nv_settings::editor_model::display_title(&key);
                        let shown = if category.is_empty() {
                            label
                        } else {
                            format!("{category}: {label}")
                        };
                        let start = text.len();
                        text.push_str(&shown);
                        links.push((start..text.len(), Link::Setting(key)));
                        i += end + 2;
                        continue;
                    }
                }
            }
            '\n' => {
                // A paragraph break stays, a soft one is a space.
                if chars.get(i + 1) == Some(&'\n') {
                    text.push('\n');
                    while chars.get(i) == Some(&'\n') {
                        i += 1;
                    }
                } else {
                    text.push(' ');
                    i += 1;
                }
                continue;
            }
            _ => {}
        }
        text.push(c);
        i += 1;
    }
    (text, links, code)
}

/// Where the keyboard is inside the editor (the context keys `inSettingsSearch`,
/// `settingsTocRowFocus` and `settingRowFocus` follow it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsFocus {
    #[default]
    None,
    Search,
    Toc,
    List,
    /// The control of the focused setting row.
    Control,
    /// The first row of the list (so Up goes back to the search box).
    FirstRow,
}

/// An open menu of the editor, drawn over the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Popup {
    /// The options of an enum setting's dropdown.
    Dropdown { key: String },
    /// The `...` menu of a setting.
    ItemMenu { key: String },
}

struct InputCell {
    input: Entity<TextInput>,
    /// The text last put in the input from the file: a `Changed` with it is not the user's.
    shown: String,
    _subscription: Subscription,
}

pub struct SettingsEditor {
    wb: WeakEntity<Workbench>,
    store: SettingsStore,
    trusted: bool,
    /// The folder the window has open: the Workspace tab's file is in it.
    folder: Option<std::path::PathBuf>,
    pub(crate) scope: Scope,
    /// The search box, whose text is the query once the debounce has passed.
    search: Entity<TextInput>,
    _search_subscription: Subscription,
    _focus_subscriptions: Vec<Subscription>,
    /// The query the list shows.
    pub(crate) query: String,
    search_generation: u64,
    items: Rc<RefCell<Vec<Item>>>,
    group_first: HashMap<String, usize>,
    result_count: usize,
    toc: Vec<TocRow>,
    selected_toc: Option<String>,
    list: ListState,
    inputs: HashMap<String, InputCell>,
    /// Inline validation messages, by setting key.
    errors: HashMap<String, String>,
    popup: Option<Popup>,
    edit_generation: u64,
    /// Ignore `Changed` while a control is being synced from the file.
    syncing: bool,
    /// A setting the list should scroll to once it is rebuilt (`#key#` links).
    pub(crate) focus_target: SettingsFocus,
    /// Searches run in this editor, most recent last (`showPreviousSearch`).
    pub(crate) history: Vec<String>,
    pub(crate) history_cursor: Option<usize>,
    /// The items drawn in the last frame.
    drawn: Rc<RefCell<BTreeSet<usize>>>,
    narrow: bool,
    focus: FocusHandle,
    /// The Themes tab, while it is the one shown.
    pub(crate) gallery: Option<crate::theme_gallery::Gallery>,
    _theme_subscription: Subscription,
}

impl SettingsEditor {
    pub(crate) fn new(
        wb: WeakEntity<Workbench>,
        store: SettingsStore,
        trusted: bool,
        folder: Option<std::path::PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = crate::theme_ext::themed_input(strings::SEARCH_PLACEHOLDER, input_style, cx);
        let subscription = cx.subscribe_in(
            &search,
            window,
            |ed, input, _: &TextInputEvent, window, cx| {
                if !ed.syncing {
                    let text = input.read(cx).text().to_string();
                    ed.search_changed(text, window.window_handle(), cx);
                }
            },
        );
        let search_focus = search.focus_handle(cx);
        let on_focus = cx.on_focus(&search_focus, window, |ed, _, cx| {
            ed.focus_target = SettingsFocus::Search;
            cx.notify();
        });
        let on_blur = cx.on_blur(&search_focus, window, |ed, _, cx| {
            if ed.focus_target == SettingsFocus::Search {
                ed.focus_target = SettingsFocus::None;
            }
            cx.notify();
        });
        let mut editor = Self {
            wb,
            store,
            trusted,
            folder,
            scope: Scope::User,
            search,
            _search_subscription: subscription,
            _focus_subscriptions: vec![on_focus, on_blur],
            query: String::new(),
            search_generation: 0,
            items: Rc::new(RefCell::new(Vec::new())),
            group_first: HashMap::new(),
            result_count: 0,
            toc: Vec::new(),
            selected_toc: None,
            list: ListState::new(0, ListAlignment::Top, px(400.)),
            inputs: HashMap::new(),
            errors: HashMap::new(),
            popup: None,
            edit_generation: 0,
            syncing: false,
            focus_target: SettingsFocus::None,
            history: Vec::new(),
            history_cursor: None,
            drawn: Rc::new(RefCell::new(BTreeSet::new())),
            narrow: false,
            focus: cx.focus_handle(),
            gallery: None,
            _theme_subscription: cx
                .observe_global::<crate::globals::ThemeGlobal>(|ed, cx| ed.reload_gallery(cx)),
        };
        editor.refresh(true, cx);
        editor
    }

    pub(crate) fn store(&self) -> &SettingsStore {
        &self.store
    }

    pub fn scope(&self) -> Scope {
        self.scope
    }

    /// The query the list shows (the search box's text after its debounce).
    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn focus_target(&self) -> SettingsFocus {
        self.focus_target
    }

    pub fn search_input(&self) -> &Entity<TextInput> {
        &self.search
    }

    /// The list's items as drawn now. For tests.
    #[doc(hidden)]
    pub fn items(&self) -> Vec<Item> {
        self.items.borrow().clone()
    }

    #[doc(hidden)]
    pub fn toc(&self) -> &[TocRow] {
        &self.toc
    }

    #[doc(hidden)]
    pub fn selected_toc(&self) -> Option<&str> {
        self.selected_toc.as_deref()
    }

    /// The count widget's text (empty without a query).
    pub fn count_text(&self) -> String {
        if self.query.trim().is_empty() {
            String::new()
        } else {
            SettingsModel::count_label(self.result_count)
        }
    }

    /// How many items the list has, and which of them the last frame drew.
    #[doc(hidden)]
    pub fn drawn_items(&self) -> (usize, Vec<usize>) {
        (
            self.items.borrow().len(),
            self.drawn.borrow().iter().copied().collect(),
        )
    }

    #[doc(hidden)]
    pub fn top_item(&self) -> usize {
        self.list.logical_scroll_top().item_ix
    }

    #[doc(hidden)]
    pub fn scroll_to_item(&self, ix: usize) {
        self.list.scroll_to(ListOffset {
            item_ix: ix,
            offset_in_item: px(0.),
        });
    }

    #[doc(hidden)]
    pub fn first_item_of(&self, group: &str) -> Option<usize> {
        self.group_first.get(group).copied()
    }

    #[doc(hidden)]
    pub fn popup(&self) -> Option<&Popup> {
        self.popup.as_ref()
    }

    #[doc(hidden)]
    pub fn error_for(&self, key: &str) -> Option<&str> {
        self.errors.get(key).map(String::as_str)
    }

    /// The text input of a text or number setting, once its row has been drawn.
    #[doc(hidden)]
    pub fn setting_input(&self, key: &str) -> Option<Entity<TextInput>> {
        self.inputs.get(key).map(|c| c.input.clone())
    }

    /// The folder the editor lists the Workspace tab of.
    pub fn folder(&self) -> Option<&std::path::Path> {
        self.folder.as_deref()
    }

    /// Test hook: `write_to` for `folder` as if typed there.
    #[doc(hidden)]
    pub fn write_for_test(
        &mut self,
        scope: Scope,
        folder: Option<std::path::PathBuf>,
        key: &str,
        value: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.write_to(
            scope,
            folder,
            Change::Set(key.to_string(), value.into()),
            window,
            cx,
        );
    }

    /// The scope tabs: User, and Workspace while a folder is open.
    pub fn tabs(&self) -> Vec<Scope> {
        if self.folder.is_some() {
            vec![Scope::User, Scope::Workspace]
        } else {
            vec![Scope::User]
        }
    }

    /// Show `query` in `scope`, and put the keyboard in the search box.
    pub fn show(&mut self, scope: Scope, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        let scope = if scope == Scope::Workspace && self.folder.is_none() {
            Scope::User
        } else {
            scope
        };
        self.scope = scope;
        self.gallery = None;
        self.set_query_now(query, cx);
        self.popup = None;
        self.refresh(true, cx);
        let focus = self.search.focus_handle(cx);
        window.focus(&focus, cx);
    }

    /// Replace the search text and apply it at once (a command, not typing).
    pub fn set_query_now(&mut self, query: &str, cx: &mut Context<Self>) {
        self.search_generation += 1;
        self.syncing = true;
        self.search
            .update(cx, |input, cx| input.set_text(query.to_string(), cx));
        self.syncing = false;
        self.apply_query(query.to_string(), cx);
    }

    pub fn set_query(&mut self, query: &str, cx: &mut Context<Self>) {
        self.set_query_now(query, cx);
    }

    fn apply_query(&mut self, query: String, cx: &mut Context<Self>) {
        if !query.trim().is_empty() && !self.history.contains(&query) {
            self.history.push(query.clone());
        }
        self.history_cursor = None;
        // A search is for a setting. (The debounce also ends for a text a command put there.)
        if self.query != query {
            self.gallery = None;
        }
        self.query = query;
        self.refresh(true, cx);
    }

    /// The search box changed: apply after the debounce (`SEARCH_DEBOUNCE`).
    fn search_changed(&mut self, text: String, window: AnyWindowHandle, cx: &mut Context<Self>) {
        self.search_generation += 1;
        let generation = self.search_generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(metrics::SEARCH_DEBOUNCE_MS))
                .await;
            // A busy app applies the query a frame later.
            nv_widgets::busy::update_when_free(window, &this, cx, |ed, cx| {
                if ed.search_generation == generation {
                    ed.apply_query(text, cx);
                }
            })
            .await;
        })
        .detach();
    }

    pub fn set_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        if scope == Scope::Workspace && self.folder.is_none() {
            return;
        }
        self.scope = scope;
        self.gallery = None;
        self.popup = None;
        self.inputs.clear();
        self.errors.clear();
        self.refresh(true, cx);
    }

    /// The workbench's settings changed (a write, a reload, trust): rebuild the rows.
    pub(crate) fn sync(
        &mut self,
        store: SettingsStore,
        trusted: bool,
        folder: Option<std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.store = store;
        self.trusted = trusted;
        // Another folder is another window in VS Code (a folder switch reloads it), so an edit
        // still waiting for its debounce is lost, and the controls start again.
        if self.folder != folder {
            self.edit_generation += 1;
            self.inputs.clear();
            self.errors.clear();
        }
        self.folder = folder;
        if self.scope == Scope::Workspace && self.folder.is_none() {
            self.scope = Scope::User;
        }
        self.reload_gallery(cx);
        self.refresh(false, cx);
    }

    fn parsed(&self) -> Query {
        parse_query(&self.query)
    }

    /// Rebuild the rows, the TOC and the count from the store; to the top when `to_top`.
    fn refresh(&mut self, to_top: bool, cx: &mut Context<Self>) {
        let parsed = self.parsed();
        let model = SettingsModel::new(&self.store, self.scope, self.trusted);
        let rows = model.rows(&parsed);
        self.result_count = rows.len();
        self.toc.clear();
        flatten_toc(&model.toc(&parsed), 0, &mut self.toc);
        let (items, first) = build_items(rows, !parsed.is_empty());
        let top = self.list.logical_scroll_top();
        self.list.reset(items.len());
        let keep = !to_top && top.item_ix < items.len();
        self.list
            .scroll_to(if keep { top } else { ListOffset::default() });
        *self.items.borrow_mut() = items;
        self.group_first = first;
        self.selected_toc = self
            .items
            .borrow()
            .first()
            .map(|i| i.group_id().to_string());
        cx.notify();
    }

    /// The TOC entry the list's top row belongs to.
    fn update_toc_selection(&mut self) {
        let top = self.list.logical_scroll_top().item_ix;
        let items = self.items.borrow();
        let group = items.get(top).map(|i| i.group_id().to_string());
        drop(items);
        if group.is_some() {
            self.selected_toc = group;
        }
    }

    /// A click on a TOC line: the list scrolls to that group.
    pub fn toc_click(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(&ix) = self.group_first.get(id) {
            self.scroll_to_item(ix);
            self.selected_toc = Some(id.to_string());
            cx.notify();
        }
    }

    /// `#key#` in a description: scroll to that setting, or search for it when it is not listed.
    pub fn reveal_setting(&mut self, key: &str, cx: &mut Context<Self>) {
        let ix = self
            .items
            .borrow()
            .iter()
            .position(|i| matches!(i, Item::Setting(r) if r.spec.key == key));
        match ix {
            Some(ix) => {
                self.scroll_to_item(ix);
                cx.notify();
            }
            None => self.set_query_now(&format!("@id:{key}"), cx),
        }
    }

    pub fn clear_filters(&mut self, cx: &mut Context<Self>) {
        let text = self.parsed().text;
        self.set_query_now(&text, cx);
    }

    pub fn set_focus_target(&mut self, target: SettingsFocus, cx: &mut Context<Self>) {
        self.focus_target = target;
        cx.notify();
    }

    /// Take the keyboard out of the search box into the body (the TOC, the list or a control).
    pub fn focus_body(
        &mut self,
        target: SettingsFocus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        self.focus_target = target;
        cx.notify();
    }

    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.search.focus_handle(cx);
        window.focus(&focus, cx);
        self.focus_target = SettingsFocus::Search;
        cx.notify();
    }

    /// Run `f` on the workbench once this event is handled (the workbench updates the editor).
    pub(crate) fn act(
        &self,
        cx: &mut Context<Self>,
        window: &mut Window,
        f: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
    ) {
        let wb = self.wb.clone();
        window.defer(cx, move |window, cx| {
            if let Some(wb) = wb.upgrade() {
                wb.update(cx, |wb, cx| f(wb, window, cx));
            }
        });
    }

    /// Write `change` to the file of the viewed scope. A refusal is shown as the status error
    /// and the controls go back to what the file holds.
    pub fn write(&mut self, change: Change, window: &mut Window, cx: &mut Context<Self>) {
        self.write_to(self.scope, self.folder.clone(), change, window, cx);
    }

    /// Write `change` to the file of `scope`: a debounced edit goes to the file it was typed in,
    /// whichever tab is open when its timer fires.
    ///
    /// `folder` is the folder the edit was typed in: a Workspace write is dropped when the window
    /// has another folder open by now (it is never made into another repository's file).
    fn write_to(
        &mut self,
        scope: Scope,
        folder: Option<std::path::PathBuf>,
        change: Change,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = cx.weak_entity();
        self.act(cx, window, move |wb, window, cx| {
            let failed = if scope == Scope::Workspace && wb.folder != folder {
                // Never written into another folder. Dropped without a message, as in VS Code:
                // there the folder switch reloads the window and the pending edit goes with it.
                tracing::warn!(
                    key = change.key(),
                    "workspace setting not written: the window has another folder open now"
                );
                true
            } else {
                wb.write_setting(scope, &change, DirtyPolicy::Save, window, cx)
                    .is_err()
            };
            if let Some(editor) = editor.upgrade() {
                editor.update(cx, |ed, cx| {
                    if failed {
                        // The control goes back to what the file holds.
                        ed.inputs.remove(change.key());
                        ed.refresh(false, cx);
                    }
                });
            }
        });
    }

    /// A checkbox click or a dropdown choice: written at once.
    pub fn set_value(
        &mut self,
        key: &str,
        value: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.popup = None;
        self.errors.remove(key);
        self.write(Change::Set(key.to_string(), value), window, cx);
    }

    /// `Reset Setting`: the key is removed from the file.
    pub fn reset(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = None;
        // A no-op for an untrusted setting (WB 8309957: `u.isUntrusted||this._onDidChangeSetting.fire`).
        if self.scope == Scope::Workspace
            && !self.trusted
            && nv_settings::schema::get(key).is_some_and(|s| s.restricted)
        {
            return;
        }
        self.errors.remove(key);
        self.write(Change::Remove(key.to_string()), window, cx);
    }

    fn input_changed(
        &mut self,
        spec: &'static SettingSpec,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.syncing {
            return;
        }
        // The text the file gave is no edit (and undoing back to it cancels a pending one).
        // The box is one line, so a value with a line break shows folded (and the fold is what
        // `set_text` reports back): that is no edit either.
        if self.inputs.get(&spec.key).is_some_and(|c| {
            c.shown == text || nv_widgets::text_input::fold_line_breaks(&c.shown) == text
        }) {
            self.edit_generation += 1;
            self.errors.remove(&spec.key);
            cx.notify();
            return;
        }
        let value = match validate(spec, &text) {
            Ok(v) => {
                self.errors.remove(&spec.key);
                v
            }
            Err(message) => {
                self.errors.insert(spec.key.clone(), message);
                cx.notify();
                return;
            }
        };
        // Typing is written after `SETTING_UPDATE_SLOW_DEBOUNCE`.
        self.edit_generation += 1;
        let generation = self.edit_generation;
        let key = spec.key.clone();
        let scope = self.scope;
        let folder = self.folder.clone();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(metrics::SLOW_UPDATE_DEBOUNCE_MS))
                .await;
            // A busy app writes it a frame later; it is never dropped.
            let window = cx.window_handle();
            nv_widgets::busy::update_window_when_free(window, cx, |window, cx| {
                this.update(cx, |ed, cx| {
                    if ed.edit_generation == generation {
                        ed.write_to(scope, folder, Change::Set(key, value), window, cx);
                    }
                })
            })
            .await;
        })
        .detach();
        cx.notify();
    }
}

/// A number or text input's text as a value of `spec`'s type, or the message that says why not.
pub fn validate(spec: &SettingSpec, text: &str) -> Result<Value, String> {
    match spec.ty {
        SettingType::Number | SettingType::Integer => {
            let n: f64 = text
                .trim()
                .parse()
                .map_err(|_| strings::NOT_A_NUMBER.to_string())?;
            if !n.is_finite() {
                return Err(strings::NOT_A_NUMBER.to_string());
            }
            if spec.ty == SettingType::Integer && n.fract() != 0.0 {
                return Err(strings::NOT_AN_INTEGER.to_string());
            }
            if let Some(min) = spec.minimum
                && n < min
            {
                return Err(strings::at_least(min));
            }
            if let Some(max) = spec.maximum
                && n > max
            {
                return Err(strings::at_most(max));
            }
            Ok(if n.fract() == 0.0 && n.abs() < 9e15 {
                Value::from(n as i64)
            } else {
                Value::from(n)
            })
        }
        _ => Ok(Value::String(text.to_string())),
    }
}

fn input_style(cx: &App) -> TextInputStyle {
    let t = cx.theme();
    TextInputStyle {
        background: gpui::transparent_black(),
        foreground: color(t, "input.foreground"),
        placeholder: color(t, "input.placeholderForeground"),
        selection: color(t, "editor.selectionBackground"),
        cursor: color(t, "editorCursor.foreground"),
    }
}

impl Focusable for SettingsEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The indicator texts of a row, as drawn after its title: "Modified in Workspace" (the other
/// scope sets it; "Also modified in" when this one does too) and "Requires workspace trust".
pub fn indicator_labels(row: &Row) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(other) = row.modified_elsewhere {
        let lead = if row.modified {
            strings::ALSO_MODIFIED_IN
        } else {
            strings::MODIFIED_IN
        };
        out.push(format!("{lead} {}", scope_label(other)));
    }
    if row.requires_trust {
        out.push(strings::REQUIRES_TRUST.to_string());
    }
    out
}

pub fn scope_label(scope: Scope) -> &'static str {
    match scope {
        Scope::User => strings::TAB_USER,
        Scope::Workspace => strings::TAB_WORKSPACE,
    }
}

/// What kind of control a setting gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Checkbox,
    Dropdown,
    Number,
    Text,
    /// Arrays, objects and mixed types: a link that opens the file.
    EditInJson,
}

pub fn control_of(spec: &SettingSpec) -> Control {
    match spec.ty {
        SettingType::Boolean => Control::Checkbox,
        SettingType::String if !spec.enum_values.is_empty() => Control::Dropdown,
        SettingType::String => Control::Text,
        SettingType::Number | SettingType::Integer => Control::Number,
        SettingType::Array | SettingType::Object | SettingType::Mixed => Control::EditInJson,
    }
}

/// A value as a number or text input shows it.
fn input_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

/// A theme colour that may be missing from a theme (`settings.*` keys), with a fallback key.
fn settings_color(t: &nv_theme::Theme, key: &str, fallback: &str) -> gpui::Hsla {
    match t.color(key) {
        Some(c) => hsla_of(c),
        None => color(t, fallback),
    }
}

impl SettingsEditor {
    fn render_item(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.drawn.borrow_mut().insert(ix);
        let Some(item) = self.items.borrow().get(ix).cloned() else {
            return div().into_any_element();
        };
        match item {
            Item::Group { id, label, level } => self.render_group(ix, &id, &label, level, cx),
            Item::Setting(row) => self.render_setting(ix, &row, window, cx),
        }
    }

    fn render_group(
        &self,
        ix: usize,
        id: &str,
        label: &str,
        level: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = cx.theme();
        let (top, right, bottom, left) = metrics::GROUP_TITLE_PADDING;
        let id = id.to_string();
        div()
            .id(("settings-group", ix))
            .debug_selector({
                let id = id.clone();
                move || format!("settings-group-{id}")
            })
            .w_full()
            .max_w(px(metrics::MAX_WIDTH))
            .mx_auto()
            .px(px(metrics::ROW_PADDING_X))
            .child(
                div()
                    .w_full()
                    .pt(px(top))
                    .pr(px(right))
                    .pb(px(bottom))
                    .pl(px(left))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(metrics::GROUP_TITLE_FONT_SIZES[level.clamp(1, 3) - 1]))
                    .text_color(settings_color(t, "settings.headerForeground", "foreground"))
                    .child(label.to_string()),
            )
            .into_any_element()
    }

    fn description_element(
        &self,
        id: (&'static str, usize),
        markdown: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = cx.theme();
        let (text, links, code) = parse_description(markdown);
        let link_style = HighlightStyle {
            color: Some(color(t, "textLink.foreground")),
            underline: Some(gpui::UnderlineStyle {
                thickness: px(1.),
                color: None,
                wavy: false,
            }),
            ..HighlightStyle::default()
        };
        let code_style = HighlightStyle {
            background_color: Some(color(t, "textPreformat.background")),
            color: Some(color(t, "textPreformat.foreground")),
            ..HighlightStyle::default()
        };
        let mut highlights: Vec<(Range<usize>, HighlightStyle)> = links
            .iter()
            .map(|(r, _)| (r.clone(), link_style))
            .chain(code.into_iter().map(|r| (r, code_style)))
            .collect();
        highlights.sort_by_key(|(r, _)| r.start);
        let ranges: Vec<Range<usize>> = links.iter().map(|(r, _)| r.clone()).collect();
        let targets: Vec<Link> = links.into_iter().map(|(_, l)| l).collect();
        let editor = cx.weak_entity();
        InteractiveText::new(id, StyledText::new(text).with_highlights(highlights))
            .on_click(ranges, move |at, window, cx| {
                let Some(link) = targets.get(at).cloned() else {
                    return;
                };
                let Some(editor) = editor.upgrade() else {
                    return;
                };
                editor.update(cx, |ed, cx| ed.follow(link, window, cx));
            })
            .into_any_element()
    }

    fn follow(&mut self, link: Link, window: &mut Window, cx: &mut Context<Self>) {
        match link {
            Link::Setting(key) => self.reveal_setting(&key, cx),
            Link::Url(url) => cx.open_url(&url),
            Link::Command(id) => self.act(cx, window, move |wb, window, cx| {
                wb.run_command(&id, window, cx)
            }),
        }
    }

    fn render_setting(
        &mut self,
        ix: usize,
        row: &Row,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let spec = row.spec;
        let key = spec.key.clone();
        let control = control_of(spec);
        let (top, side, bottom) = metrics::ITEM_PADDING;
        let bottom = if control == Control::Checkbox {
            metrics::BOOL_PADDING_BOTTOM
        } else {
            bottom
        };
        let (
            fg,
            header_fg,
            border_error,
            error_bg,
            error_fg,
            modified,
            link_fg,
            hover_bg,
            focus_bg,
        ) = {
            let t = cx.theme();
            (
                color(t, "foreground"),
                settings_color(t, "settings.headerForeground", "foreground"),
                color(t, "inputValidation.errorBorder"),
                color(t, "inputValidation.errorBackground"),
                color(t, "inputValidation.errorForeground"),
                settings_color(t, "settings.modifiedItemIndicator", "focusBorder"),
                color(t, "textLink.foreground"),
                settings_color(t, "settings.rowHoverBackground", "list.hoverBackground"),
                settings_color(t, "settings.focusedRowBackground", "list.hoverBackground"),
            )
        };
        let _ = (fg, focus_bg);

        // The title: "Category: Label", then the indicators.
        let mut title = div()
            .flex()
            .flex_wrap()
            .items_baseline()
            .pb(px(2.))
            .text_color(header_fg);
        if !row.category.is_empty() {
            title = title.child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .opacity(0.9)
                    .child(format!("{}: ", row.category)),
            );
        }
        title = title.child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .mr(px(metrics::LABEL_MARGIN_RIGHT))
                .child(row.label.clone()),
        );
        if let Some(other) = row.modified_elsewhere {
            let lead = if row.modified {
                strings::ALSO_MODIFIED_IN
            } else {
                strings::MODIFIED_IN
            };
            let k = key.clone();
            title = title.child(
                div()
                    .flex()
                    .italic()
                    .text_color(fg)
                    .opacity(0.9)
                    .mr(px(metrics::LABEL_MARGIN_RIGHT))
                    .child(format!("{lead} "))
                    .child(
                        div()
                            .id(("setting-scope-link", ix))
                            .debug_selector({
                                let k = key.clone();
                                move || format!("setting-modified-in-{k}")
                            })
                            .text_color(link_fg)
                            .underline()
                            .cursor_pointer()
                            .child(scope_label(other))
                            .on_click(cx.listener(move |ed, _, _, cx| {
                                ed.set_scope(other, cx);
                                ed.reveal_setting(&k, cx);
                            })),
                    ),
            );
        }
        if row.requires_trust {
            title = title.child(
                div()
                    .id(("setting-trust", ix))
                    .debug_selector({
                        let k = key.clone();
                        move || format!("setting-trust-{k}")
                    })
                    .italic()
                    .text_color(link_fg)
                    .underline()
                    .cursor_pointer()
                    .child(strings::REQUIRES_TRUST)
                    .on_click(cx.listener(|ed, _, window, cx| {
                        ed.act(cx, window, |wb, window, cx| {
                            wb.run_command("workbench.trust.manage", window, cx)
                        });
                    })),
            );
        }

        let description =
            self.description_element(("setting-description", ix), &spec.description, cx);

        let value_row = match control {
            Control::Checkbox => {
                let checked = row.value.as_bool().unwrap_or(false);
                let k = key.clone();
                let toggle = cx.listener(move |ed, _, window, cx| {
                    ed.set_value(&k, Value::Bool(!checked), window, cx);
                });
                let k2 = key.clone();
                let toggle2 = cx.listener(move |ed, _, window, cx| {
                    ed.set_value(&k2, Value::Bool(!checked), window, cx);
                });
                let t = cx.theme();
                let bg = settings_color(t, "settings.checkboxBackground", "checkbox.background");
                let cfg = settings_color(t, "settings.checkboxForeground", "checkbox.foreground");
                let border = settings_color(t, "settings.checkboxBorder", "checkbox.border");
                div()
                    .flex()
                    .items_start()
                    .child(
                        div()
                            .id(("setting-checkbox", ix))
                            .debug_selector({
                                let k = key.clone();
                                move || format!("setting-checkbox-{k}")
                            })
                            .flex_none()
                            .size(px(metrics::CHECKBOX_SIZE))
                            .mr(px(metrics::CHECKBOX_MARGIN_RIGHT))
                            .rounded(px(3.))
                            .border_1()
                            .border_color(border)
                            .bg(bg)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .when(checked, |d| d.child(icon(Icon::Check, px(16.), cfg)))
                            .on_click(toggle),
                    )
                    .child(
                        div()
                            .id(("setting-bool-description", ix))
                            .flex_1()
                            .cursor_pointer()
                            .opacity(0.9)
                            .child(description)
                            .on_click(toggle2),
                    )
                    .into_any_element()
            }
            Control::Dropdown => {
                let current = row.value.as_str().unwrap_or("").to_string();
                let t = cx.theme();
                let bg = settings_color(t, "settings.dropdownBackground", "dropdown.background");
                let dfg = settings_color(t, "settings.dropdownForeground", "dropdown.foreground");
                let border = settings_color(t, "settings.dropdownBorder", "dropdown.border");
                let open = self.popup == Some(Popup::Dropdown { key: key.clone() });
                let k = key.clone();
                let mut wrap = div().relative().child(
                    div()
                        .id(("setting-dropdown", ix))
                        .debug_selector({
                            let k = key.clone();
                            move || format!("setting-dropdown-{k}")
                        })
                        .w(px(metrics::SELECT_WIDTH))
                        .h(px(metrics::SELECT_HEIGHT))
                        .px(px(6.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .border_1()
                        .border_color(border)
                        .bg(bg)
                        .text_color(dfg)
                        .cursor_pointer()
                        .child(current.clone())
                        .child(icon(Icon::ChevronDown, px(16.), dfg))
                        .on_click(cx.listener(move |ed, _, _, cx| {
                            ed.popup = if ed.popup == Some(Popup::Dropdown { key: k.clone() }) {
                                None
                            } else {
                                Some(Popup::Dropdown { key: k.clone() })
                            };
                            cx.notify();
                        })),
                );
                if open {
                    let list_border =
                        settings_color(t, "settings.dropdownListBorder", "dropdown.border");
                    let options = spec.enum_values.iter().enumerate().map(|(i, option)| {
                        let k = key.clone();
                        let o = option.clone();
                        div()
                            .id(("setting-option", i))
                            .debug_selector(move || format!("dropdown-option-{i}"))
                            .px(px(6.))
                            .h(px(metrics::SELECT_HEIGHT))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .when(*option == current, |d| d.font_weight(FontWeight::BOLD))
                            .hover(|s| s.bg(hover_bg))
                            .child(option.clone())
                            .on_click(cx.listener(move |ed, _, window, cx| {
                                ed.set_value(&k, Value::String(o.clone()), window, cx);
                            }))
                    });
                    wrap = wrap.child(deferred(
                        div()
                            .absolute()
                            .top(px(metrics::SELECT_HEIGHT))
                            .left_0()
                            .w(px(metrics::SELECT_WIDTH))
                            .border_1()
                            .border_color(list_border)
                            .bg(bg)
                            .text_color(dfg)
                            .occlude()
                            .children(options),
                    ));
                }
                let enum_description = spec
                    .enum_descriptions
                    .get(
                        spec.enum_values
                            .iter()
                            .position(|v| *v == current)
                            .unwrap_or(usize::MAX),
                    )
                    .filter(|d| !d.is_empty())
                    .cloned();
                div()
                    .child(description)
                    .child(div().mt(px(metrics::VALUE_MARGIN_TOP)).child(wrap))
                    .when_some(enum_description, |d, text| {
                        d.child(div().mt(px(4.)).opacity(0.9).child(text))
                    })
                    .into_any_element()
            }
            Control::Number | Control::Text => {
                let width = if control == Control::Number {
                    metrics::NUMBER_MIN_WIDTH
                } else {
                    metrics::TEXT_WIDTH
                };
                let input = self.input_for(spec, &row.value, window, cx);
                let t = cx.theme();
                let (bg, ifg, border) = if control == Control::Number {
                    (
                        settings_color(t, "settings.numberInputBackground", "input.background"),
                        settings_color(t, "settings.numberInputForeground", "input.foreground"),
                        settings_color(t, "settings.numberInputBorder", "input.border"),
                    )
                } else {
                    (
                        settings_color(t, "settings.textInputBackground", "input.background"),
                        settings_color(t, "settings.textInputForeground", "input.foreground"),
                        settings_color(t, "settings.textInputBorder", "input.border"),
                    )
                };
                let error = self.errors.get(&key).cloned();
                div()
                    .child(description)
                    .child(
                        div()
                            .mt(px(metrics::VALUE_MARGIN_TOP))
                            .relative()
                            .child(
                                div()
                                    .debug_selector({
                                        let k = key.clone();
                                        move || format!("setting-input-{k}")
                                    })
                                    .w(px(width))
                                    .border_1()
                                    .border_color(if error.is_some() {
                                        border_error
                                    } else {
                                        border
                                    })
                                    .bg(bg)
                                    .text_color(ifg)
                                    .child(input),
                            )
                            .when_some(error, |d, message| {
                                d.child(
                                    div()
                                        .debug_selector({
                                            let k = key.clone();
                                            move || format!("setting-error-{k}")
                                        })
                                        .w(px(width.max(metrics::NUMBER_MIN_WIDTH)))
                                        .p(px(metrics::VALIDATION_PADDING))
                                        .border_1()
                                        .border_color(border_error)
                                        .bg(error_bg)
                                        .text_color(error_fg)
                                        .child(message),
                                )
                            }),
                    )
                    .into_any_element()
            }
            Control::EditInJson => {
                let k = key.clone();
                div()
                    .child(description)
                    .child(
                        div()
                            .id(("setting-edit-json", ix))
                            .debug_selector({
                                let k = key.clone();
                                move || format!("setting-edit-json-{k}")
                            })
                            .mt(px(9.))
                            .text_color(link_fg)
                            .underline()
                            .cursor_pointer()
                            .child(strings::EDIT_IN_JSON)
                            .on_click(cx.listener(move |ed, _, window, cx| {
                                ed.edit_in_json(&k, window, cx)
                            })),
                    )
                    .into_any_element()
            }
        };

        // The `...` menu and its popup.
        let menu_open = self.popup == Some(Popup::ItemMenu { key: key.clone() });
        let k = key.clone();
        let toolbar = div()
            .id(("setting-toolbar", ix))
            .debug_selector({
                let k = key.clone();
                move || format!("setting-menu-{k}")
            })
            .absolute()
            .left(px(metrics::TOOLBAR_LEFT))
            .top(px(metrics::TOOLBAR_TOP))
            .size(px(metrics::TOOLBAR_SIZE))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .opacity(if menu_open { 1.0 } else { 0.5 })
            .child(icon(Icon::SettingsGear, px(16.), header_fg))
            .on_click(cx.listener(move |ed, _, _, cx| {
                ed.popup = if ed.popup == Some(Popup::ItemMenu { key: k.clone() }) {
                    None
                } else {
                    Some(Popup::ItemMenu { key: k.clone() })
                };
                cx.notify();
            }));
        let menu = menu_open.then(|| self.render_item_menu(ix, row, cx));

        div()
            .id(("setting-row", ix))
            .debug_selector({
                let k = key.clone();
                move || format!("setting-row-{k}")
            })
            .w_full()
            .max_w(px(metrics::MAX_WIDTH))
            .mx_auto()
            .px(px(metrics::ROW_PADDING_X))
            .line_height(gpui::relative(metrics::ROW_LINE_HEIGHT_EM))
            .child(
                div()
                    .relative()
                    .pt(px(top))
                    .px(px(side))
                    .pb(px(bottom))
                    .hover(|s| s.bg(hover_bg))
                    .when(row.modified, |d| {
                        d.child(
                            div()
                                .debug_selector({
                                    let k = key.clone();
                                    move || format!("setting-modified-bar-{k}")
                                })
                                .absolute()
                                .left(px(metrics::MODIFIED_BAR_LEFT))
                                .top(px(metrics::MODIFIED_BAR_TOP))
                                .bottom(px(metrics::MODIFIED_BAR_BOTTOM))
                                .w(px(metrics::MODIFIED_BAR_WIDTH))
                                .bg(modified),
                        )
                    })
                    .child(toolbar)
                    .children(menu)
                    .child(title)
                    .child(value_row),
            )
            .into_any_element()
    }

    fn render_item_menu(&self, ix: usize, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme();
        let bg = color(t, "menu.background");
        let fg = color(t, "menu.foreground");
        let border = color(t, "menu.border");
        let sel = color(t, "menu.selectionBackground");
        #[derive(Clone, Copy)]
        enum Act {
            Reset,
            CopyId,
            CopyJson,
            CopyUrl,
            EditJson,
        }
        let mut entries: Vec<(&'static str, &'static str, Act)> = Vec::new();
        if row.modified {
            entries.push(("reset", strings::RESET, Act::Reset));
        }
        entries.push(("copy-id", strings::COPY_ID, Act::CopyId));
        entries.push(("copy-json", strings::COPY_JSON, Act::CopyJson));
        entries.push(("copy-url", strings::COPY_URL, Act::CopyUrl));
        entries.push(("edit-json", strings::EDIT_IN_JSON, Act::EditJson));
        let key = row.spec.key.clone();
        let value = row.value.clone();
        let items = entries.into_iter().map(|(name, label, act)| {
            let key = key.clone();
            let value = value.clone();
            div()
                .id(name)
                .debug_selector(move || format!("item-menu-{name}"))
                .px(px(12.))
                .py(px(4.))
                .cursor_pointer()
                .hover(|s| s.bg(sel))
                .child(label)
                .on_click(cx.listener(move |ed, _, window, cx| {
                    ed.popup = None;
                    match act {
                        Act::Reset => ed.reset(&key, window, cx),
                        Act::CopyId => {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(key.clone()))
                        }
                        Act::CopyJson => cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                            copy_as_json(&key, &value),
                        )),
                        Act::CopyUrl => cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                            strings::setting_url(&key),
                        )),
                        Act::EditJson => ed.edit_in_json(&key, window, cx),
                    }
                    cx.notify();
                }))
        });
        deferred(
            div()
                .id(("setting-item-menu", ix))
                .absolute()
                .left(px(metrics::TOOLBAR_LEFT))
                .top(px(metrics::TOOLBAR_TOP + metrics::TOOLBAR_SIZE))
                .min_w(px(180.))
                .py(px(4.))
                .border_1()
                .border_color(border)
                .bg(bg)
                .text_color(fg)
                .occlude()
                .children(items),
        )
        .into_any_element()
    }

    /// The text or number input of a setting, kept between frames so typing survives a redraw.
    fn input_for(
        &mut self,
        spec: &'static SettingSpec,
        value: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextInput> {
        let text = input_text(value);
        if let Some(cell) = self.inputs.get_mut(&spec.key) {
            // The file changed under the box (a reset, another window): show it, unless the
            // user is typing in it.
            if cell.shown != text && !cell.input.focus_handle(cx).is_focused(window) {
                cell.shown = text.clone();
                let input = cell.input.clone();
                input.update(cx, |i, cx| i.set_text(text, cx));
            }
            return cell.input.clone();
        }
        let input = crate::theme_ext::themed_input("", input_style, cx);
        input.update(cx, |i, cx| i.set_text(text.clone(), cx));
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |ed, input, _: &TextInputEvent, window, cx| {
                let text = input.read(cx).text().to_string();
                ed.input_changed(spec, text, window, cx);
            },
        );
        self.inputs.insert(
            spec.key.clone(),
            InputCell {
                input: input.clone(),
                shown: text,
                _subscription: subscription,
            },
        );
        input
    }

    /// `Edit in settings.json`: the viewed scope's file with the key selected (added with its
    /// default first when it is not there).
    pub fn edit_in_json(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let scope = self.scope;
        let key = key.to_string();
        self.act(cx, window, move |wb, window, cx| {
            wb.edit_in_settings_json(scope, &key, window, cx)
        });
    }
}

/// `"key": value`, what `Copy Setting as JSON` puts on the clipboard.
pub fn copy_as_json(key: &str, value: &Value) -> String {
    format!(
        "\"{key}\": {}",
        serde_json::to_string_pretty(value).unwrap_or_else(|_| "null".into())
    )
}

impl Render for SettingsEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drawn.borrow_mut().clear();
        self.narrow = f32::from(window.viewport_size().width) < metrics::NARROW_TOTAL_WIDTH;
        self.update_toc_selection();
        let (bg, fg, muted, input_border, header_border, header_fg, link_fg, tab_border) = {
            let t = cx.theme();
            (
                color(t, "editor.background"),
                color(t, "foreground"),
                color(t, "descriptionForeground"),
                color(t, "input.border"),
                settings_color(t, "settings.headerBorder", "panel.border"),
                settings_color(t, "settings.headerForeground", "foreground"),
                color(t, "textLink.foreground"),
                settings_color(t, "settings.headerForeground", "foreground"),
            )
        };
        let parsed = self.parsed();
        let has_filters = !parsed.filters.is_empty();
        let searching = !self.query.trim().is_empty();
        let no_results = searching && self.result_count == 0;
        let scope = self.scope;

        let themes_open = self.gallery.is_some();
        let tab = |id: &'static str, label: &'static str, checked: bool| {
            let (pt, px_, pb) = metrics::TAB_PADDING;
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .pt(px(pt))
                .px(px(px_))
                .pb(px(pb))
                .text_size(px(metrics::TAB_FONT_SIZE))
                .cursor_pointer()
                .opacity(if checked { 1.0 } else { 0.9 })
                .text_color(if checked { header_fg } else { fg })
                .border_b_1()
                .border_color(if checked {
                    tab_border
                } else {
                    gpui::transparent_black()
                })
                .child(label)
        };
        let mut tabs: Vec<_> = self
            .tabs()
            .into_iter()
            .map(|to| {
                let id = match to {
                    Scope::User => "settings-tab-user",
                    Scope::Workspace => "settings-tab-workspace",
                };
                tab(id, scope_label(to), to == scope && !themes_open)
                    .on_click(cx.listener(move |ed, _, _, cx| ed.set_scope(to, cx)))
            })
            .collect();
        tabs.push(
            tab(
                "settings-tab-themes",
                crate::theme_gallery::strings::TAB,
                themes_open,
            )
            .on_click(cx.listener(|ed, _, _, cx| ed.show_gallery(cx))),
        );

        let search_box = div()
            .relative()
            .w_full()
            .border_1()
            .border_color(input_border)
            .child(div().pr(px(160.)).child(self.search.clone()))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .right_0()
                    .h_full()
                    .mr(px(1.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(has_filters, |d| {
                        d.child(
                            div()
                                .id("settings-clear-filters")
                                .debug_selector(|| "settings-clear-filters".into())
                                .text_color(link_fg)
                                .underline()
                                .cursor_pointer()
                                .child(strings::CLEAR_FILTERS)
                                .on_click(cx.listener(|ed, _, _, cx| ed.clear_filters(cx))),
                        )
                    })
                    .child(
                        div()
                            .debug_selector(|| "settings-count".into())
                            .mr(px(metrics::COUNT_MARGIN_RIGHT))
                            .pb(px(3.))
                            .text_color(muted)
                            .child(self.count_text()),
                    ),
            );

        let header = div()
            .w_full()
            .max_w(px(metrics::MAX_WIDTH))
            .mx_auto()
            .mt(px(metrics::HEADER_MARGIN_TOP))
            .pt(px(metrics::HEADER_PADDING_TOP))
            .px(px(metrics::HEADER_PADDING_X))
            .debug_selector(|| "settings-header".into())
            .flex_none()
            .child(search_box)
            .child(
                div()
                    .mt(px(metrics::CONTROLS_MARGIN_TOP))
                    .flex()
                    .border_b_1()
                    .border_color(header_border)
                    .children(tabs),
            );

        if themes_open {
            return div()
                .id("settings-editor")
                .debug_selector(|| "settings-editor".into())
                .track_focus(&self.focus)
                .size_full()
                .max_w(px(metrics::MAX_WIDTH))
                .mx_auto()
                .flex()
                .flex_col()
                .overflow_hidden()
                .bg(bg)
                .text_color(fg)
                .child(header)
                .child(self.render_gallery(cx));
        }

        let toc = (!self.narrow && !no_results).then(|| {
            let selected = self.selected_toc.clone();
            let rows = self.toc.iter().enumerate().map(|(i, row)| {
                let id = row.id.clone();
                let is_selected = selected.as_deref() == Some(row.id.as_str());
                let sid = row.id.clone();
                div()
                    .id(("settings-toc-row", i))
                    .debug_selector(move || format!("settings-toc-{sid}"))
                    .pl(px(row.depth as f32 * 12.))
                    .line_height(px(metrics::TOC_ROW_LINE_HEIGHT))
                    .flex()
                    .cursor_pointer()
                    .text_color(fg)
                    .when(!is_selected, |d| d.opacity(0.9))
                    .when(is_selected, |d| d.font_weight(FontWeight::BOLD))
                    .child(row.label.clone())
                    .when(searching, |d| {
                        d.child(
                            div()
                                .ml(px(3.))
                                .opacity(0.8)
                                .child(format!("({})", row.count)),
                        )
                    })
                    .on_click(cx.listener(move |ed, _, _, cx| ed.toc_click(&id, cx)))
            });
            div()
                .debug_selector(|| "settings-toc".into())
                .flex_none()
                .w(px(metrics::TOC_WIDTH + metrics::TOC_PADDING_LEFT))
                .h_full()
                .pl(px(metrics::TOC_PADDING_LEFT))
                .overflow_hidden()
                .children(rows)
        });

        let list = list(
            self.list.clone(),
            cx.processor(|this, ix, window, cx| this.render_item(ix, window, cx)),
        )
        .size_full();

        let body = div()
            .flex_1()
            .min_h_0()
            .mt(px(metrics::BODY_MARGIN_TOP))
            .w_full()
            .max_w(px(metrics::MAX_WIDTH))
            .mx_auto()
            .flex()
            .children(toc)
            .child(if no_results {
                div()
                    .id("settings-no-results")
                    .debug_selector(|| "settings-no-results".into())
                    .flex_1()
                    .mt(px(metrics::NO_RESULTS_MARGIN_TOP - metrics::BODY_MARGIN_TOP).max(px(0.)))
                    .px(px(metrics::NO_RESULTS_PADDING_X))
                    .child(SettingsModel::count_label(0))
                    .child(
                        div()
                            .id("settings-no-results-clear")
                            .text_color(link_fg)
                            .underline()
                            .cursor_pointer()
                            .child(strings::CLEAR_FILTERS)
                            .on_click(cx.listener(|ed, _, _, cx| ed.set_query_now("", cx))),
                    )
                    .into_any_element()
            } else {
                div()
                    .debug_selector(|| "settings-tree".into())
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(list)
                    .into_any_element()
            });

        div()
            .id("settings-editor")
            .debug_selector(|| "settings-editor".into())
            .track_focus(&self.focus)
            .size_full()
            .max_w(px(metrics::MAX_WIDTH))
            .mx_auto()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(bg)
            .text_color(fg)
            .child(header)
            .child(body)
    }
}

impl Workbench {
    /// Hand the Settings editor (when one is open) the settings it lists.
    pub(crate) fn sync_settings_editor(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.settings_editor_view() else {
            return;
        };
        let store = self.settings.clone();
        let trusted = self.is_workspace_trusted();
        let folder = self.folder.clone();
        view.update(cx, |ed, cx| ed.sync(store, trusted, folder, cx));
    }

    /// `Edit in settings.json`: the file of `scope` with `key` selected; the key is added with
    /// its default value first when the file does not have it.
    pub fn edit_in_settings_json(
        &mut self,
        scope: Scope,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = (match scope {
            Scope::User => crate::settings::user_settings_file(cx),
            Scope::Workspace => self
                .folder
                .as_deref()
                .map(nv_settings::workspace_settings_path),
        }) else {
            return;
        };
        let present = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| nv_settings::Layer::parse_value(&t).ok())
            .is_some_and(|v| {
                v.get(key).is_some()
                    || nv_settings::Layer::from_value(v)
                        .is_ok_and(|l| l.to_value()["tree"] != Value::Null && has_dotted(&l, key))
            });
        if !present {
            let default = self
                .settings
                .default_value(key)
                .or_else(|| schema::get(key).map(|s| s.default.clone()))
                .unwrap_or(Value::Null);
            let change = Change::Set(key.to_string(), default);
            if self
                .write_setting(scope, &change, DirtyPolicy::Refuse, window, cx)
                .is_err()
            {
                return;
            }
        }
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let needle = format!("\"{key}\"");
        let Some(start) = text.find(&needle) else {
            self.open_path(path, window, cx);
            return;
        };
        let pos = |offset: usize| {
            let before = &text[..offset];
            let line = before.matches('\n').count() as u32;
            let from = before.rfind('\n').map_or(0, |i| i + 1);
            nv_lsp::lsp::Position::new(line, text[from..offset].encode_utf16().count() as u32)
        };
        self.reveal_lsp_range_as(
            path,
            nv_lsp::lsp::Range::new(pos(start), pos(start + needle.len())),
            true,
            crate::navigation::SelectionSource::Jump,
            window,
            cx,
        );
    }
}

fn has_dotted(layer: &nv_settings::Layer, key: &str) -> bool {
    let tree = &layer.to_value()["tree"];
    let mut node = tree;
    for part in key.split('.') {
        match node.get(part) {
            Some(n) => node = n,
            None => return false,
        }
    }
    true
}
