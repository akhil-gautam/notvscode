//! The Keyboard Shortcuts editor (VS Code's `KeybindingsEditor`, id
//! `workbench.editor.keybindings`): a pinned tab with a search box, a virtual table of every
//! keybinding, the define widget, the row menu and the inline `when` edit.
//!
//! The rows are [`nv_keymap::editor_model::EditorModel`]; the view keeps only the indexes of
//! the rows shown and builds the rows in view. Every write goes through
//! [`Workbench::edit_keybindings`] and the table is rebuilt from the file, so the file and the
//! table always agree. Measures are the constants of [`metrics`], checked against
//! `tests/fixtures/css/keybindings-editor.txt`.
use crate::{
    documents::PaneKind,
    globals::ThemeExt,
    keybindings_commands::{KeybindingEdit, KeybindingsAction, entry_json},
    lists::{ListCommand, ListMove},
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{
    AnyElement, AnyWindowHandle, App, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    FontWeight, HighlightStyle, IntoElement, ListAlignment, ListOffset, ListState, MouseButton,
    MouseDownEvent, Pixels, Point, Render, SharedString, StyledText, Subscription, WeakEntity,
    Window, anchored, deferred, div, list, prelude::*, px, relative,
};
use nv_icons::{Icon, icon};
use nv_keymap::{
    ContextKeys, KeyChord,
    editor_model::{EditorModel, KeybindingRow, Show, Sort, highlight_spans, split_source_filter},
    mac_label,
};
use nv_widgets::{TextInput, TextInputEvent, TextInputStyle};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap},
    ops::Range,
    rc::Rc,
    time::Duration,
};

pub mod metrics {
    pub const EDITOR_PADDING: (f32, f32, f32, f32) = (11.0, 0.0, 0.0, 27.0);
    pub const HEADER_PADDING: (f32, f32, f32, f32) = (0.0, 10.0, 11.0, 0.0);
    pub const ACTIONS_RIGHT: f32 = 10.0;
    pub const ACTIONS_MARGIN_TOP: f32 = 4.0;
    pub const BADGE_MARGIN_RIGHT: f32 = 8.0;
    pub const BADGE_PADDING: f32 = 4.0;
    pub const ACTION_ICON: (f32, f32) = (16.0, 18.0);
    pub const ACTION_MARGIN_RIGHT: f32 = 4.0;
    pub const ROW_ICON_SIZE: f32 = 16.0;
    pub const ROW_ICON_MARGIN_TOP: f32 = 3.0;
    pub const DEFAULT_LABEL_OPACITY: f32 = 0.8;
    pub const DEFAULT_LABEL_MARGIN_TOP: f32 = 2.0;
    pub const CODE_FONT_PERCENT: f32 = 90.0;
    pub const CHIP_PADDING: (f32, f32) = (1.0, 4.0);
    pub const CHIP_RADIUS: f32 = 4.0;
    pub const KEY_LABEL_PADDING_LEFT: f32 = 10.0;
    pub const WHEN_EMPTY_PADDING_LEFT: f32 = 4.0;
    pub const CELL_PADDING_LEFT: f32 = 10.0;
    pub const FIRST_CELL_PADDING_LEFT: f32 = 20.0;
    pub const COLUMN_WEIGHTS: [f32; 4] = [0.3, 0.2, 0.35, 0.15];
    pub const ACTIONS_COLUMN_WIDTH: f32 = 40.0;
    pub const HEADER_ROW_HEIGHT: f32 = 30.0;
    pub const ROW_HEIGHT: f32 = 24.0;
    pub const ROW_HEIGHT_WITH_ID: f32 = 40.0;
    pub const WIDGET_WIDTH: f32 = 400.0;
    pub const WIDGET_HEIGHT: f32 = 110.0;
}
pub mod strings {
    pub const COLUMNS: [&str; 4] = ["Command", "Keybinding", "When", "Source"];
    pub const CHORD_TO: &str = "chord to";
    pub const RECORDING_BADGE: &str = "Recording Keys";
    pub const EDITOR_TITLE: &str = "Keyboard Shortcuts";
    pub const SEARCH_PLACEHOLDER: &str = "Type to search in keybindings";
    pub const RECORDING_PLACEHOLDER: &str = "Recording Keys. Press Escape to exit";
    pub const DEFINE_MESSAGE: &str = "Press desired key combination and then press ENTER.";
    pub const NO_WHEN: &str = "-";
}

/// The part of the editor that has the keyboard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KbFocus {
    #[default]
    None,
    /// The search box (also while it records keys).
    Search,
    /// The table.
    Table,
    /// The `when` cell being edited.
    When,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WidgetMode {
    Define,
    Add,
}

/// The define widget: the chords typed so far for `row`.
struct Widget {
    mode: WidgetMode,
    row: KeybindingRow,
    chords: Vec<KeyChord>,
}

pub struct WidgetInfo {
    pub message: String,
    pub text: String,
    pub chords: usize,
    pub existing: usize,
    pub existing_text: Option<String>,
}

/// What a row shows, built once per model and query rather than on every frame: shared
/// strings (cloning one is a reference count), the highlight spans of the query, the chords.
struct RowText {
    label: SharedString,
    label_spans: Vec<Range<usize>>,
    command: SharedString,
    command_spans: Vec<Range<usize>>,
    when: Option<(SharedString, Vec<Range<usize>>)>,
    chords: Vec<SharedString>,
    shows_id: bool,
}

struct WhenEdit {
    input: Entity<TextInput>,
    /// The selected suggestion, and whether Escape hid them (until the text changes).
    selected: usize,
    hidden: bool,
    _subscriptions: Vec<Subscription>,
}

struct Menu {
    pos: usize,
    at: Point<Pixels>,
}

/// A change to `keybindings.json` and the command whose row to show afterwards.
pub(crate) type Effect = (KeybindingEdit, Option<String>);

#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuAct {
    Copy,
    CopyId,
    CopyTitle,
    Change,
    Add,
    Remove,
    Reset,
    When,
    Same,
}

enum MenuEntry {
    Separator,
    Item {
        name: &'static str,
        label: &'static str,
        enabled: bool,
        act: MenuAct,
    },
}

pub struct KeybindingsEditor {
    wb: WeakEntity<Workbench>,
    model: Rc<EditorModel>,
    /// The rows shown, as indexes into the model.
    shown: Vec<usize>,
    /// What `shown` answers: the query without its source filter, the order and the filter.
    shown_for: Option<(String, Sort, Show)>,
    query: String,
    sort: Sort,
    search: Entity<TextInput>,
    search_generation: u64,
    /// Ignore the search box's `Changed` while the editor itself sets the text.
    syncing: bool,
    history: Vec<String>,
    recording: bool,
    recorded: Vec<KeyChord>,
    list: ListState,
    selected: Option<usize>,
    focus: FocusHandle,
    table_focus: FocusHandle,
    /// The define widget's: it takes the focus while it is open and cancels when it loses it.
    widget_focus: FocusHandle,
    kb_focus: KbFocus,
    widget: Option<Widget>,
    when_edit: Option<WhenEdit>,
    menu: Option<Menu>,
    drawn: Rc<RefCell<BTreeSet<usize>>>,
    /// The text of each row drawn, by model row index (cleared when the model or the query
    /// changes), and how many were built.
    row_text: RefCell<HashMap<usize, Rc<RowText>>>,
    row_text_builds: Cell<usize>,
    /// How many times the model was replaced (for tests: one write is one rebuild).
    model_sets: usize,
    _subscriptions: Vec<Subscription>,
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

/// The identifier the cursor is at the end of in a `when` expression.
fn last_token(text: &str) -> &str {
    let start = text
        .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
        .map_or(0, |i| i + 1);
    &text[start..]
}

impl KeybindingsEditor {
    pub(crate) fn new(
        wb: WeakEntity<Workbench>,
        model: Rc<EditorModel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let style = input_style(cx);
        let search = cx.new(|cx| TextInput::new(strings::SEARCH_PLACEHOLDER, style, cx));
        let changed = cx.subscribe_in(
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
        let table_focus = cx.focus_handle();
        let widget_focus = cx.focus_handle();
        let mut subscriptions = vec![changed];
        // The bundle's `this._keybindingInputWidget.onBlur(() => this.onCancel())`.
        subscriptions.push(cx.on_blur(&widget_focus, window, |ed, _, cx| {
            if ed.widget.take().is_some() {
                cx.notify();
            }
        }));
        for (handle, part) in [
            (search_focus, KbFocus::Search),
            (table_focus.clone(), KbFocus::Table),
        ] {
            subscriptions.push(cx.on_focus(&handle, window, move |ed, _, cx| {
                ed.kb_focus = part;
                cx.notify();
            }));
            subscriptions.push(cx.on_blur(&handle, window, move |ed, _, cx| {
                if ed.kb_focus == part {
                    ed.kb_focus = KbFocus::None;
                }
                cx.notify();
            }));
        }
        let mut editor = Self {
            wb,
            model,
            shown: Vec::new(),
            shown_for: None,
            query: String::new(),
            sort: Sort::Alphabetical,
            search,
            search_generation: 0,
            syncing: false,
            history: Vec::new(),
            recording: false,
            recorded: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(400.)),
            selected: None,
            focus: cx.focus_handle(),
            table_focus,
            widget_focus,
            kb_focus: KbFocus::None,
            widget: None,
            when_edit: None,
            menu: None,
            drawn: Rc::new(RefCell::new(BTreeSet::new())),
            row_text: RefCell::new(HashMap::new()),
            row_text_builds: Cell::new(0),
            model_sets: 0,
            _subscriptions: subscriptions,
        };
        editor.refresh(true, cx);
        editor
    }

    // --- what tests and the workbench read ---

    pub fn status_text(&self) -> String {
        self.model.status(self.shown.len(), self.sort)
    }

    pub fn shown_count(&self) -> usize {
        self.shown.len()
    }

    fn row_at(&self, pos: usize) -> Option<&KeybindingRow> {
        self.shown.get(pos).and_then(|&i| self.model.row(i))
    }

    pub fn row_command(&self, pos: usize) -> Option<String> {
        self.row_at(pos).map(|r| r.command.clone())
    }

    pub fn row_key(&self, pos: usize) -> Option<String> {
        self.row_at(pos).and_then(|r| r.key.clone())
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn search_input(&self) -> &Entity<TextInput> {
        &self.search
    }

    pub fn sort(&self) -> Sort {
        self.sort
    }

    pub fn is_recording(&self) -> bool {
        self.recording
    }

    pub fn kb_focus(&self) -> KbFocus {
        self.kb_focus
    }

    pub fn drawn_rows(&self) -> Vec<usize> {
        self.drawn.borrow().iter().copied().collect()
    }

    pub fn when_editing(&self) -> Option<Entity<TextInput>> {
        self.when_edit.as_ref().map(|w| w.input.clone())
    }

    /// The context keys that start with the identifier `prefix` ends in.
    pub fn when_completions(&self, prefix: &str) -> Vec<String> {
        let token = last_token(prefix).to_lowercase();
        if token.is_empty() {
            return Vec::new();
        }
        crate::CONTEXT_KEYS
            .iter()
            .filter(|k| k.to_lowercase().starts_with(&token))
            .map(|k| (*k).to_string())
            .collect()
    }

    /// The suggestions showing under the `when` input: the context keys the identifier being
    /// typed starts, at most eight, none once it is complete or Escape hid them.
    pub fn when_suggestions(&self, cx: &App) -> Vec<String> {
        let Some(edit) = self.when_edit.as_ref().filter(|e| !e.hidden) else {
            return Vec::new();
        };
        let text = edit.input.read(cx).text().to_string();
        let mut offered = self.when_completions(&text);
        if offered.len() == 1 && offered[0] == last_token(&text) {
            offered.clear();
        }
        offered.truncate(8);
        offered
    }

    /// The selected suggestion's index while suggestions show.
    pub fn when_selected_suggestion(&self, cx: &App) -> Option<usize> {
        let count = self.when_suggestions(cx).len();
        (count > 0).then(|| {
            self.when_edit
                .as_ref()
                .map_or(0, |e| e.selected.min(count - 1))
        })
    }

    /// `selectNextSuggestion` / `selectPrevSuggestion` for the `when` suggestions; false when
    /// none shows.
    pub(crate) fn when_select(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        let count = self.when_suggestions(cx).len();
        let Some(current) = self.when_selected_suggestion(cx) else {
            return false;
        };
        if let Some(edit) = self.when_edit.as_mut() {
            edit.selected = (current as isize + delta).rem_euclid(count as isize) as usize;
        }
        cx.notify();
        true
    }

    /// `acceptSelectedSuggestion` for the `when` suggestions; false when none shows.
    pub(crate) fn when_accept_suggestion(&mut self, cx: &mut Context<Self>) -> bool {
        let offered = self.when_suggestions(cx);
        let Some(ix) = self.when_selected_suggestion(cx) else {
            return false;
        };
        self.complete_when(&offered[ix], cx);
        true
    }

    /// `hideSuggestWidget` for the `when` suggestions; false when none shows.
    pub(crate) fn when_hide_suggestions(&mut self, cx: &mut Context<Self>) -> bool {
        if self.when_selected_suggestion(cx).is_none() {
            return false;
        }
        if let Some(edit) = self.when_edit.as_mut() {
            edit.hidden = true;
        }
        cx.notify();
        true
    }

    pub fn widget(&self) -> Option<WidgetInfo> {
        let w = self.widget.as_ref()?;
        let text = join_chords(&w.chords);
        let existing = if w.chords.is_empty() {
            0
        } else {
            self.model
                .conflicts(&text)
                .iter()
                .filter(|r| r.command != w.row.command)
                .count()
        };
        let existing_text = (existing > 0).then(|| {
            if existing == 1 {
                "1 existing command has this keybinding".to_string()
            } else {
                format!("{existing} existing commands have this keybinding")
            }
        });
        Some(WidgetInfo {
            message: strings::DEFINE_MESSAGE.to_string(),
            text,
            chords: w.chords.len(),
            existing,
            existing_text,
        })
    }

    /// The Show Same Keybindings / Remove / ... menu of the row at `pos`, as the labels
    /// (`"|"` between groups) and whether each can be run.
    pub fn menu_items(&self) -> Vec<(String, bool)> {
        let Some(menu) = &self.menu else {
            return Vec::new();
        };
        self.menu_entries(menu.pos)
            .into_iter()
            .map(|e| match e {
                MenuEntry::Separator => ("|".to_string(), true),
                MenuEntry::Item { label, enabled, .. } => (label.to_string(), enabled),
            })
            .collect()
    }

    fn menu_entries(&self, pos: usize) -> Vec<MenuEntry> {
        let Some(row) = self.row_at(pos) else {
            return Vec::new();
        };
        let has_key = row.key.is_some();
        let item = |name, label, enabled, act| MenuEntry::Item {
            name,
            label,
            enabled,
            act,
        };
        [
            item("copy", "Copy", true, MenuAct::Copy),
            item("copy-id", "Copy Command ID", true, MenuAct::CopyId),
            item("copy-title", "Copy Command Title", true, MenuAct::CopyTitle),
            MenuEntry::Separator,
        ]
        .into_iter()
        .chain(if has_key {
            // A bound row changes its keybinding or adds another.
            vec![
                item("change", "Change Keybinding...", true, MenuAct::Change),
                item("add", "Add Keybinding...", true, MenuAct::Add),
            ]
        } else {
            // An unbound row has the one item, which defines its keybinding.
            vec![item("add", "Add Keybinding...", true, MenuAct::Change)]
        })
        .chain([
            MenuEntry::Separator,
            item("remove", "Remove Keybinding", has_key, MenuAct::Remove),
            item("reset", "Reset Keybinding", !row.is_default, MenuAct::Reset),
            MenuEntry::Separator,
            item("when", "Change When Expression", has_key, MenuAct::When),
            MenuEntry::Separator,
            item("same", "Show Same Keybindings", has_key, MenuAct::Same),
        ])
        .collect()
    }

    // --- the query and the rows ---

    pub fn set_query_now(&mut self, query: &str, cx: &mut Context<Self>) {
        self.search_generation += 1;
        self.syncing = true;
        self.search
            .update(cx, |input, cx| input.set_text(query.to_string(), cx));
        self.syncing = false;
        self.apply_query(query.to_string(), cx);
    }

    fn apply_query(&mut self, query: String, cx: &mut Context<Self>) {
        if !query.trim().is_empty() && !self.history.contains(&query) {
            self.history.push(query.clone());
        }
        self.query = query;
        self.row_text.borrow_mut().clear();
        self.refresh(true, cx);
    }

    /// The search box changed: apply after the debounce.
    fn search_changed(&mut self, text: String, window: AnyWindowHandle, cx: &mut Context<Self>) {
        self.search_generation += 1;
        let generation = self.search_generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(SEARCH_DEBOUNCE_MS))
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
        cx.notify();
    }

    /// Recompute the rows for the query, the order and the source filter. A query that only
    /// adds to the last one (no quotes) filters the rows already shown.
    fn refresh(&mut self, to_top: bool, cx: &mut Context<Self>) {
        let (show, rest) = split_source_filter(&self.query);
        let rest = rest.to_string();
        let within = match &self.shown_for {
            Some((old, sort, shown))
                if *sort == self.sort
                    && *shown == show
                    && !old.contains('"')
                    && !rest.contains('"')
                    && rest.starts_with(old.as_str()) =>
            {
                Some(self.shown.as_slice())
            }
            _ => None,
        };
        let shown = self.model.visible(&rest, self.sort, show, within);
        self.shown = shown;
        self.shown_for = Some((rest, self.sort, show));
        self.selected = None;
        self.menu = None;
        self.list.reset(self.shown.len());
        if to_top {
            self.list.scroll_to(ListOffset::default());
        }
        cx.notify();
    }

    /// The model was rebuilt (a write, a reload): show it with the same query, and select the
    /// row of `reveal` or the row that was selected.
    pub(crate) fn set_model(
        &mut self,
        model: Rc<EditorModel>,
        reveal: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let previous = self
            .selected
            .and_then(|p| self.row_at(p))
            .map(|r| (r.command.clone(), r.key.clone(), r.when.clone()));
        self.model = model;
        self.model_sets += 1;
        self.row_text.borrow_mut().clear();
        self.shown_for = None;
        self.refresh(false, cx);
        let at = match (&reveal, previous) {
            (Some(command), _) => {
                let rows = (0..self.shown.len())
                    .filter(|&p| self.row_at(p).is_some_and(|r| &r.command == command));
                rows.clone()
                    .find(|&p| {
                        self.row_at(p)
                            .is_some_and(|r| r.source == nv_keymap::editor_model::Source::User)
                    })
                    .or_else(|| rows.clone().next())
            }
            (None, Some((command, key, when))) => (0..self.shown.len()).find(|&p| {
                self.row_at(p)
                    .is_some_and(|r| r.command == command && r.key == key && r.when == when)
            }),
            (None, None) => None,
        };
        if let Some(pos) = at {
            self.selected = Some(pos);
            self.list.scroll_to_reveal_item(pos);
        }
        cx.notify();
    }

    // --- focus and selection ---

    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.search.focus_handle(cx);
        window.focus(&focus, cx);
        self.kb_focus = KbFocus::Search;
        self.search.update(cx, |i, cx| i.select_all(cx));
        cx.notify();
    }

    pub fn focus_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.table_focus, cx);
        self.kb_focus = KbFocus::Table;
        cx.notify();
    }

    /// Select the row at `pos` the way a click does, and give the table the focus.
    pub fn select(&mut self, pos: usize, window: &mut Window, cx: &mut Context<Self>) {
        if pos >= self.shown.len() {
            return;
        }
        self.selected = Some(pos);
        self.menu = None;
        self.focus_table(window, cx);
    }

    pub(crate) fn move_selection(
        &mut self,
        mv: ListMove,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let n = self.shown.len();
        if n == 0 {
            return;
        }
        let page = self.drawn.borrow().len().saturating_sub(1).max(5);
        let to = match (mv, self.selected) {
            (ListMove::Down, None) => 0,
            (ListMove::Down, Some(i)) => (i + 1).min(n - 1),
            (ListMove::Up, None) => n - 1,
            (ListMove::Up, Some(i)) => i.saturating_sub(1),
            (ListMove::First, _) => 0,
            (ListMove::Last, _) => n - 1,
            (ListMove::PageDown, i) => (i.unwrap_or(0) + page).min(n - 1),
            (ListMove::PageUp, i) => i.unwrap_or(0).saturating_sub(page),
        };
        self.selected = Some(to);
        self.list.scroll_to_reveal_item(to);
        self.focus_table(window, cx);
    }

    // --- the commands ---

    /// What a `keybindings.editor.*` command does to the editor; a change to the file is
    /// returned for the workbench to make.
    pub(crate) fn action(
        &mut self,
        action: KeybindingsAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Effect> {
        use KeybindingsAction as A;
        let row = self.selected.and_then(|p| self.row_at(p)).cloned();
        let effect = match action {
            A::Add => {
                self.open_widget(WidgetMode::Add, window, cx);
                None
            }
            A::Define => {
                self.open_widget(WidgetMode::Define, window, cx);
                None
            }
            A::Remove => row
                .filter(|r| r.key.is_some())
                .map(|r| (r.command.clone(), KeybindingEdit::Remove(r)))
                .map(|(c, e)| (e, Some(c))),
            A::Reset => row
                .map(|r| (r.command.clone(), KeybindingEdit::Reset(r)))
                .map(|(c, e)| (e, Some(c))),
            A::Copy => {
                if let Some(r) = &row {
                    cx.write_to_clipboard(ClipboardItem::new_string(entry_json(r)));
                }
                None
            }
            A::CopyCommand => {
                if let Some(r) = &row {
                    cx.write_to_clipboard(ClipboardItem::new_string(r.command.clone()));
                }
                None
            }
            A::CopyTitle => {
                if let Some(r) = &row {
                    cx.write_to_clipboard(ClipboardItem::new_string(r.label()));
                }
                None
            }
            A::ShowConflicts => {
                if let Some(key) = row.and_then(|r| r.key) {
                    self.set_query_now(&format!("\"{key}\""), cx);
                }
                None
            }
            A::ShowDefault => {
                self.set_query_now("@source:system", cx);
                None
            }
            A::ShowUser => {
                self.set_query_now("@source:user", cx);
                None
            }
            A::ToggleSortByPrecedence => {
                self.toggle_sort(cx);
                None
            }
            A::RecordSearchKeys => {
                self.toggle_recording(window, cx);
                None
            }
            A::Search => {
                self.focus_search(window, cx);
                None
            }
            A::ClearSearchResults => {
                self.recorded.clear();
                self.set_query_now("", cx);
                self.focus_search(window, cx);
                None
            }
            A::FocusKeybindings => {
                if self.selected.is_none() && !self.shown.is_empty() {
                    self.selected = Some(0);
                }
                self.focus_table(window, cx);
                None
            }
            A::DefineWhen => {
                self.begin_when(window, cx);
                None
            }
            A::AcceptWhen => self.accept_when(window, cx),
            A::RejectWhen => {
                self.end_when(window, cx);
                None
            }
            A::ClearSearchHistory => {
                self.history.clear();
                None
            }
        };
        cx.notify();
        effect
    }

    fn toggle_sort(&mut self, cx: &mut Context<Self>) {
        self.sort = match self.sort {
            Sort::Alphabetical => Sort::Precedence,
            Sort::Precedence => Sort::Alphabetical,
        };
        self.refresh(true, cx);
    }

    fn toggle_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.recording = !self.recording;
        self.recorded.clear();
        let placeholder = if self.recording {
            strings::RECORDING_PLACEHOLDER
        } else {
            strings::SEARCH_PLACEHOLDER
        };
        self.search
            .update(cx, |i, cx| i.set_placeholder(placeholder, cx));
        self.focus_search(window, cx);
    }

    // --- the define widget ---

    fn open_widget(&mut self, mode: WidgetMode, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.selected.and_then(|p| self.row_at(p)).cloned() else {
            return;
        };
        self.menu = None;
        self.widget = Some(Widget {
            mode,
            row,
            chords: Vec::new(),
        });
        window.focus(&self.widget_focus, cx);
        cx.notify();
    }

    fn close_widget(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.widget = None;
        self.focus_table(window, cx);
    }

    /// Whether this editor is taking the keys as a chord being typed.
    pub(crate) fn capturing(&self, window: &Window, cx: &App) -> bool {
        // An open widget captures only while it has the focus: one left open without it
        // (focus taken back by a click) must not turn the keys typed elsewhere into a chord.
        (self.widget.is_some() && self.widget_focus.contains_focused(window, cx))
            || (self.recording && self.kb_focus == KbFocus::Search)
    }

    /// A key while [`Self::capturing`]: the chord is typed into the widget or the search.
    pub(crate) fn capture(
        &mut self,
        ks: &gpui::Keystroke,
        candidates: &[KeyChord],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Effect> {
        let escape = ks.key == "escape";
        let enter = ks.key == "enter" && !ks.modifiers.modified();
        if let Some(widget) = &mut self.widget {
            if escape {
                if widget.chords.is_empty() {
                    self.close_widget(window, cx);
                } else {
                    widget.chords.clear();
                }
            } else if enter {
                if widget.chords.is_empty() {
                    self.close_widget(window, cx);
                } else {
                    let effect = self.accept_widget();
                    self.close_widget(window, cx);
                    return effect;
                }
            } else if let Some(chord) = candidates.first() {
                if widget.chords.len() == 2 {
                    widget.chords.clear();
                }
                widget.chords.push(chord.clone());
            }
            cx.notify();
            return None;
        }
        if escape {
            self.toggle_recording(window, cx);
        } else if enter {
            self.focus_table(window, cx);
        } else if let Some(chord) = candidates.first() {
            if self.recorded.len() == 2 {
                self.recorded.clear();
            }
            self.recorded.push(chord.clone());
            let text = format!("\"{}\"", join_chords(&self.recorded));
            self.set_query_now(&text, cx);
        }
        None
    }

    fn accept_widget(&mut self) -> Option<Effect> {
        let widget = self.widget.as_ref()?;
        let key = join_chords(&widget.chords);
        let row = widget.row.clone();
        let command = row.command.clone();
        let edit = if widget.mode == WidgetMode::Add || row.key.is_none() {
            KeybindingEdit::Add {
                key,
                command: command.clone(),
                when: row.when.clone(),
            }
        } else {
            KeybindingEdit::Edit {
                when: row.when.clone(),
                row,
                key,
            }
        };
        Some((edit, Some(command)))
    }

    // --- the inline `when` edit ---

    fn begin_when(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self
            .selected
            .and_then(|p| self.row_at(p))
            .filter(|r| r.key.is_some())
            .cloned()
        else {
            return;
        };
        let style = input_style(cx);
        let input = cx.new(|cx| TextInput::new("", style, cx));
        input.update(cx, |i, cx| {
            i.set_text(row.when.clone().unwrap_or_default(), cx)
        });
        let handle = input.focus_handle(cx);
        let changed = cx.subscribe(&input, |ed, _, _: &TextInputEvent, cx| {
            if let Some(edit) = ed.when_edit.as_mut() {
                edit.selected = 0;
                edit.hidden = false;
            }
            cx.notify();
        });
        let blurred = cx.on_blur(&handle, window, |ed, window, cx| {
            if ed.kb_focus == KbFocus::When {
                ed.end_when(window, cx);
            }
        });
        self.when_edit = Some(WhenEdit {
            input,
            selected: 0,
            hidden: false,
            _subscriptions: vec![changed, blurred],
        });
        window.focus(&handle, cx);
        self.kb_focus = KbFocus::When;
        cx.notify();
    }

    fn end_when(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.when_edit = None;
        self.focus_table(window, cx);
    }

    fn accept_when(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Effect> {
        let edit = self.when_edit.as_ref()?;
        let text = edit.input.read(cx).text().trim().to_string();
        let row = self.selected.and_then(|p| self.row_at(p)).cloned()?;
        self.end_when(window, cx);
        let command = row.command.clone();
        Some((
            KeybindingEdit::Edit {
                key: row.key.clone().unwrap_or_default(),
                when: (!text.is_empty()).then_some(text),
                row,
            },
            Some(command),
        ))
    }

    // --- the row menu ---

    pub fn open_menu(
        &mut self,
        pos: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select(pos, window, cx);
        self.menu = Some(Menu { pos, at });
        cx.notify();
    }

    fn run_menu(&mut self, act: MenuAct, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        use KeybindingsAction as A;
        let action = match act {
            MenuAct::Copy => A::Copy,
            MenuAct::CopyId => A::CopyCommand,
            MenuAct::CopyTitle => A::CopyTitle,
            MenuAct::Change => A::Define,
            MenuAct::Add => A::Add,
            MenuAct::Remove => A::Remove,
            MenuAct::Reset => A::Reset,
            MenuAct::When => A::DefineWhen,
            MenuAct::Same => A::ShowConflicts,
        };
        if let Some(effect) = self.action(action, window, cx) {
            self.dispatch(effect, window, cx);
        }
    }

    /// Hand a change to the workbench once this event is handled (the workbench updates the
    /// editor).
    fn dispatch(&self, effect: Effect, window: &mut Window, cx: &mut Context<Self>) {
        let wb = self.wb.clone();
        window.defer(cx, move |window, cx| {
            if let Some(wb) = wb.upgrade() {
                wb.update(cx, |wb, cx| wb.run_keybinding_effect(effect, window, cx));
            }
        });
    }

    // --- drawing ---

    /// How many times the model was replaced.
    #[doc(hidden)]
    pub fn model_sets(&self) -> usize {
        self.model_sets
    }

    /// How many rows' texts were built (for tests: drawing again builds none).
    #[doc(hidden)]
    pub fn row_text_builds(&self) -> usize {
        self.row_text_builds.get()
    }

    /// The text of the row at model index `index`, built on first use.
    fn row_text(&self, index: usize, row: &KeybindingRow) -> Rc<RowText> {
        if let Some(text) = self.row_text.borrow().get(&index) {
            return text.clone();
        }
        self.row_text_builds.set(self.row_text_builds.get() + 1);
        let (_, rest) = split_source_filter(&self.query);
        let spans = |text: &str| {
            if rest.trim_start().starts_with('"') {
                Vec::new()
            } else {
                highlight_spans(text, rest)
            }
        };
        let label = self
            .model
            .label(index)
            .map_or_else(|| row.label(), str::to_string);
        let text = Rc::new(RowText {
            label_spans: spans(&label),
            label: label.into(),
            command_spans: spans(&row.command),
            command: row.command.clone().into(),
            when: row
                .when
                .as_deref()
                .map(|w| (SharedString::from(w.to_string()), spans(w))),
            chords: row
                .key
                .as_deref()
                .map(|k| k.split_whitespace().map(|c| mac_label(c).into()).collect())
                .unwrap_or_default(),
            shows_id: self.shows_id(row),
        });
        self.row_text.borrow_mut().insert(index, text.clone());
        text
    }

    /// The command id is a second line when the search matched the id and the title is shown.
    fn shows_id(&self, row: &KeybindingRow) -> bool {
        if row.title == row.command {
            return false;
        }
        let (_, rest) = split_source_filter(&self.query);
        let rest = rest.trim();
        if rest.is_empty() || rest.starts_with('"') {
            return false;
        }
        let id = row.command.to_lowercase();
        rest.split_whitespace()
            .all(|w| id.contains(&w.to_lowercase()))
    }

    fn highlighted(&self, text: &SharedString, spans: &[Range<usize>], cx: &App) -> AnyElement {
        if spans.is_empty() {
            return text.clone().into_any_element();
        }
        let t = cx.theme();
        let style = HighlightStyle {
            font_weight: Some(FontWeight::BOLD),
            color: Some(color(t, "list.highlightForeground")),
            ..HighlightStyle::default()
        };
        StyledText::new(text.clone())
            .with_highlights(spans.iter().map(|r| (r.clone(), style)))
            .into_any_element()
    }

    fn chips(&self, chords: &[SharedString], cx: &App) -> AnyElement {
        let t = cx.theme();
        let (bg, fg, border) = (
            color(t, "keybindingLabel.background"),
            color(t, "keybindingLabel.foreground"),
            color(t, "keybindingLabel.border"),
        );
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .pl(px(metrics::KEY_LABEL_PADDING_LEFT))
            .children(chords.iter().map(|chord| {
                div()
                    .px(px(metrics::CHIP_PADDING.1))
                    .py(px(metrics::CHIP_PADDING.0))
                    .rounded(px(metrics::CHIP_RADIUS))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .text_color(fg)
                    .child(chord.clone())
            }))
            .into_any_element()
    }

    /// The background of row `pos` when it is not selected: odd rows have
    /// `keybindingTable.rowsBackground` (`.monaco-list-row[data-parity=odd]`).
    pub fn row_background(&self, pos: usize, cx: &App) -> Option<gpui::Hsla> {
        (pos % 2 == 1 && self.selected != Some(pos))
            .then(|| color(cx.theme(), "keybindingTable.rowsBackground"))
    }

    fn render_row(
        &mut self,
        pos: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let _ = window;
        self.drawn.borrow_mut().insert(pos);
        // Borrow the row from the model (a clone of the `Rc`), not a copy of it.
        let model = self.model.clone();
        let Some(index) = self.shown.get(pos).copied() else {
            return div().into_any_element();
        };
        let Some(row) = model.row(index) else {
            return div().into_any_element();
        };
        let text = self.row_text(index, row);
        let t = cx.theme();
        let selected = self.selected == Some(pos);
        let table_focused = matches!(self.kb_focus, KbFocus::Table | KbFocus::When);
        let (select_bg, select_fg) = if table_focused {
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
        let hover = color(t, "list.hoverBackground");
        let fg = color(t, "foreground");
        let link = color(t, "textLink.foreground");
        let show_id = text.shows_id;
        let height = if show_id {
            metrics::ROW_HEIGHT_WITH_ID
        } else {
            metrics::ROW_HEIGHT
        };
        let editing_when = selected && self.when_edit.is_some();

        let action_cell = div()
            .flex_none()
            .w(px(metrics::ACTIONS_COLUMN_WIDTH))
            .h_full()
            .flex()
            .items_start()
            .justify_center()
            .pt(px(metrics::ROW_ICON_MARGIN_TOP))
            .child(
                div()
                    .id(("kb-row-action", pos))
                    .cursor_pointer()
                    .text_color(link)
                    .child(icon(
                        if row.key.is_some() {
                            Icon::Edit
                        } else {
                            Icon::Add
                        },
                        px(metrics::ROW_ICON_SIZE),
                        link,
                    ))
                    .on_click(cx.listener(move |ed, _, window, cx| {
                        ed.select(pos, window, cx);
                        ed.open_widget(WidgetMode::Define, window, cx);
                    })),
            );

        let command_cell = div()
            .w(relative(metrics::COLUMN_WEIGHTS[0]))
            .pl(px(
                metrics::FIRST_CELL_PADDING_LEFT - metrics::CELL_PADDING_LEFT
            ))
            .child(self.highlighted(&text.label, &text.label_spans, cx))
            .when(show_id, |d| {
                d.child(
                    div()
                        .text_size(px(11.))
                        .opacity(metrics::DEFAULT_LABEL_OPACITY)
                        .child(self.highlighted(&text.command, &text.command_spans, cx)),
                )
            });
        let key_cell = div()
            .w(relative(metrics::COLUMN_WEIGHTS[1]))
            .children(row.key.as_ref().map(|_| self.chips(&text.chords, cx)));
        let when_cell = div()
            .relative()
            .w(relative(metrics::COLUMN_WEIGHTS[2]))
            .child(if editing_when {
                let input = self.when_edit.as_ref().map(|w| w.input.clone());
                let completions = self.when_suggestions(cx);
                let selected_suggestion = self.when_selected_suggestion(cx);
                let weak = cx.weak_entity();
                div()
                    .debug_selector(|| "kb-when-input".to_string())
                    .children(input)
                    .when(!completions.is_empty(), |d| {
                        let menu_bg = color(cx.theme(), "editorSuggestWidget.background");
                        let menu_border = color(cx.theme(), "editorSuggestWidget.border");
                        d.child(deferred(
                            div()
                                .absolute()
                                .top(px(metrics::ROW_HEIGHT))
                                .left_0()
                                .w(px(260.))
                                .border_1()
                                .border_color(menu_border)
                                .bg(menu_bg)
                                .occlude()
                                .children(completions.into_iter().enumerate().map(|(i, c)| {
                                    let weak = weak.clone();
                                    let insert = c.clone();
                                    div()
                                        .id(("kb-when-completion", i))
                                        .px(px(6.))
                                        .cursor_pointer()
                                        .when(selected_suggestion == Some(i), |d| d.bg(select_bg))
                                        .hover(|s| s.bg(hover))
                                        .child(c)
                                        .on_click(move |_, _, cx| {
                                            if let Some(ed) = weak.upgrade() {
                                                ed.update(cx, |ed, cx| {
                                                    ed.complete_when(&insert, cx)
                                                });
                                            }
                                        })
                                })),
                        ))
                    })
                    .into_any_element()
            } else if let Some((when, spans)) = &text.when {
                self.highlighted(when, spans, cx)
            } else {
                div()
                    .pl(px(metrics::WHEN_EMPTY_PADDING_LEFT))
                    .child(strings::NO_WHEN)
                    .into_any_element()
            });
        let source_cell = div()
            .w(relative(metrics::COLUMN_WEIGHTS[3]))
            .child(row.source.label());

        div()
            .id(("kb-row", pos))
            .debug_selector(move || format!("kb-row-{pos}"))
            .flex()
            .items_start()
            .w_full()
            .h(px(height))
            .overflow_hidden()
            .text_color(if selected { select_fg } else { fg })
            .when(selected, |d| d.bg(select_bg))
            .when_some(self.row_background(pos, cx), |d, odd| d.bg(odd))
            .when(!selected, |d| d.hover(|s| s.bg(hover)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ed, e: &MouseDownEvent, window, cx| {
                    ed.select(pos, window, cx);
                    if e.click_count >= 2 {
                        ed.open_widget(WidgetMode::Define, window, cx);
                        // The table's own focus-on-click runs after this and would take the
                        // focus back from the widget.
                        window.prevent_default();
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |ed, e: &MouseDownEvent, window, cx| {
                    ed.open_menu(pos, e.position, window, cx);
                }),
            )
            .child(action_cell)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_start()
                    .gap_0()
                    .pl(px(metrics::CELL_PADDING_LEFT))
                    .child(command_cell)
                    .child(key_cell)
                    .child(when_cell)
                    .child(source_cell),
            )
            .into_any_element()
    }

    /// Put `key` where the identifier at the end of the `when` text is.
    fn complete_when(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(edit) = &self.when_edit else {
            return;
        };
        let text = edit.input.read(cx).text().to_string();
        let token = last_token(&text).len();
        let new = format!("{}{key}", &text[..text.len() - token]);
        edit.input.update(cx, |i, cx| i.set_text(new, cx));
    }

    fn render_widget(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let info = self.widget()?;
        let t = cx.theme();
        let bg = color(t, "editorWidget.background");
        let fg = color(t, "editorWidget.foreground");
        let border = color(t, "editorWidget.border");
        let link = color(t, "textLink.foreground");
        let chips = self
            .widget
            .as_ref()
            .map(|w| {
                w.chords
                    .iter()
                    .map(|c| mac_label(&c.to_string()))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let existing = info.existing_text.clone();
        let text = info.text.clone();
        Some(
            div()
                .track_focus(&self.widget_focus)
                .absolute()
                // `DefineKeybindingWidget.layout`: centred, `(height - 110) / 2` from the top.
                .top(relative(0.5))
                .mt(px(-metrics::WIDGET_HEIGHT / 2.))
                .left(relative(0.5))
                .ml(px(-metrics::WIDGET_WIDTH / 2.))
                .w(px(metrics::WIDGET_WIDTH))
                .h(px(metrics::WIDGET_HEIGHT))
                .debug_selector(|| "kb-widget".to_string())
                .border_1()
                .border_color(border)
                .bg(bg)
                .text_color(fg)
                .p(px(8.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .occlude()
                .child(info.message)
                .child(div().flex().items_center().gap(px(6.)).h(px(26.)).children(
                    chips.into_iter().enumerate().flat_map(|(i, label)| {
                        let mut out: Vec<AnyElement> = Vec::new();
                        if i == 1 {
                            out.push(
                                div()
                                    .debug_selector(|| "kb-widget-chord-to".to_string())
                                    .child(strings::CHORD_TO)
                                    .into_any_element(),
                            );
                        }
                        out.push(
                            div()
                                .px(px(4.))
                                .rounded(px(metrics::CHIP_RADIUS))
                                .bg(gpui::rgba(0x8080802b))
                                .child(label)
                                .into_any_element(),
                        );
                        out
                    }),
                ))
                .children(existing.map(|label| {
                    div()
                        .id("kb-widget-existing")
                        .debug_selector(|| "kb-widget-existing".to_string())
                        .text_color(link)
                        .underline()
                        .cursor_pointer()
                        .child(label)
                        .on_click(cx.listener(move |ed, _, window, cx| {
                            ed.widget = None;
                            ed.set_query_now(&format!("\"{text}\""), cx);
                            ed.focus_table(window, cx);
                        }))
                }))
                .into_any_element(),
        )
    }

    fn render_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.menu.as_ref()?;
        let t = cx.theme();
        let bg = color(t, "menu.background");
        let fg = color(t, "menu.foreground");
        let border = color(t, "menu.border");
        let sel = color(t, "menu.selectionBackground");
        let sep = color(t, "menu.separatorBackground");
        let items = self
            .menu_entries(menu.pos)
            .into_iter()
            .enumerate()
            .map(|(i, e)| match e {
                MenuEntry::Separator => div().h(px(1.)).my(px(4.)).bg(sep).into_any_element(),
                MenuEntry::Item {
                    name,
                    label,
                    enabled,
                    act,
                } => div()
                    .id(("kb-menu-item", i))
                    .debug_selector(move || format!("kb-menu-{name}"))
                    .px(px(12.))
                    .py(px(3.))
                    .when(enabled, |d| {
                        d.cursor_pointer().hover(|s| s.bg(sel)).on_click(
                            cx.listener(move |ed, _, window, cx| ed.run_menu(act, window, cx)),
                        )
                    })
                    .when(!enabled, |d| d.opacity(0.5))
                    .child(label)
                    .into_any_element(),
            });
        Some(
            deferred(
                anchored().position(menu.at).snap_to_window().child(
                    div()
                        .min_w(px(200.))
                        .py(px(4.))
                        .border_1()
                        .border_color(border)
                        .bg(bg)
                        .text_color(fg)
                        .occlude()
                        .on_mouse_down_out(cx.listener(|ed, _, _, cx| {
                            ed.menu = None;
                            cx.notify();
                        }))
                        .children(items),
                ),
            )
            .into_any_element(),
        )
    }
}

fn join_chords(chords: &[KeyChord]) -> String {
    chords
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

const SEARCH_DEBOUNCE_MS: u64 = 300;

impl Focusable for KeybindingsEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for KeybindingsEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drawn.borrow_mut().clear();
        let t = cx.theme();
        let (bg, fg, input_border, header_bg, header_fg) = (
            color(t, "editor.background"),
            color(t, "foreground"),
            color(t, "input.border"),
            color(t, "keybindingTable.headerBackground"),
            color(t, "foreground"),
        );
        let badge_bg = color(t, "badge.background");
        let badge_fg = color(t, "badge.foreground");
        let badge_border = color(t, "contrastBorder");
        let toggle_on = color(t, "inputOption.activeBackground");
        let toggle_border = color(t, "inputOption.activeBorder");

        let (pt, pr, pb, pl) = metrics::EDITOR_PADDING;
        let (hpt, hpr, hpb, hpl) = metrics::HEADER_PADDING;
        let recording = self.recording;
        let by_precedence = self.sort == Sort::Precedence;
        let has_query = !self.query.is_empty();
        let toggle = |id: &'static str, glyph: Icon, on: bool| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .flex_none()
                .w(px(metrics::ACTION_ICON.0 + 6.))
                .h(px(metrics::ACTION_ICON.1 + 4.))
                .mr(px(metrics::ACTION_MARGIN_RIGHT))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .border_1()
                .border_color(if on {
                    toggle_border
                } else {
                    gpui::transparent_black()
                })
                .when(on, |d| d.bg(toggle_on))
                .child(icon(glyph, px(metrics::ACTION_ICON.0), fg))
        };
        let actions = div()
            .absolute()
            .top_0()
            .right(px(metrics::ACTIONS_RIGHT))
            .mt(px(metrics::ACTIONS_MARGIN_TOP))
            .flex()
            .items_center()
            .when(recording, |d| {
                d.child(
                    div()
                        .debug_selector(|| "kb-recording-badge".to_string())
                        .mr(px(metrics::BADGE_MARGIN_RIGHT))
                        .p(px(metrics::BADGE_PADDING))
                        .border_1()
                        .border_color(badge_border)
                        .bg(badge_bg)
                        .text_color(badge_fg)
                        .child(strings::RECORDING_BADGE),
                )
            })
            .child(
                toggle("kb-record-toggle", Icon::RecordKeys, recording).on_click(cx.listener(
                    |ed, _, window, cx| {
                        ed.toggle_recording(window, cx);
                    },
                )),
            )
            .child(
                toggle("kb-sort-toggle", Icon::SortPrecedence, by_precedence)
                    .on_click(cx.listener(|ed, _, _, cx| ed.toggle_sort(cx))),
            )
            .child(
                // Clear Search Results: enabled while the search has text.
                toggle("kb-clear-toggle", Icon::ClearAll, false)
                    .when(!has_query, |d| d.opacity(0.4))
                    .on_click(cx.listener(|ed, _, window, cx| {
                        if !ed.query.is_empty() {
                            ed.recorded.clear();
                            ed.set_query_now("", cx);
                            ed.focus_search(window, cx);
                        }
                    })),
            );
        let header = div()
            .flex_none()
            .pt(px(hpt))
            .pr(px(hpr))
            .pb(px(hpb))
            .pl(px(hpl))
            .child(
                div()
                    .relative()
                    .w_full()
                    .border_1()
                    .border_color(input_border)
                    .child(
                        div()
                            .pr(px(190.
                                + metrics::ACTION_ICON.0
                                + 6.
                                + metrics::ACTION_MARGIN_RIGHT))
                            .child(self.search.clone()),
                    )
                    .child(actions),
            );

        let columns = div()
            .flex_none()
            .flex()
            .items_center()
            .w_full()
            .h(px(metrics::HEADER_ROW_HEIGHT))
            .bg(header_bg)
            .text_color(header_fg)
            .font_weight(FontWeight::BOLD)
            .child(div().flex_none().w(px(metrics::ACTIONS_COLUMN_WIDTH)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .pl(px(metrics::CELL_PADDING_LEFT))
                    .children(strings::COLUMNS.iter().enumerate().map(|(i, name)| {
                        let name: &'static str = name;
                        div()
                            .debug_selector(move || format!("kb-header-{name}"))
                            .w(relative(metrics::COLUMN_WEIGHTS[i]))
                            .when(i == 0, |d| {
                                d.pl(px(
                                    metrics::FIRST_CELL_PADDING_LEFT - metrics::CELL_PADDING_LEFT
                                ))
                            })
                            .child(name)
                    })),
            );

        let rows = list(
            self.list.clone(),
            cx.processor(|this, ix, window, cx| this.render_row(ix, window, cx)),
        )
        .size_full();
        let table = div()
            .id("kb-table")
            .track_focus(&self.table_focus)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(columns)
            .child(div().flex_1().min_h_0().child(rows));

        div()
            .id("kb-editor")
            .debug_selector(|| "kb-editor".to_string())
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .pt(px(pt))
            .pr(px(pr))
            .pb(px(pb))
            .pl(px(pl))
            .bg(bg)
            .text_color(fg)
            .child(header)
            .child(table)
            .children(self.render_widget(cx))
            .children(self.render_menu(cx))
    }
}

impl Workbench {
    /// The open Keyboard Shortcuts editor.
    #[doc(hidden)]
    pub fn keybindings_editor_view(&self) -> Option<Entity<KeybindingsEditor>> {
        self.documents
            .iter()
            .filter_map(|d| d.pane.as_ref())
            .find(|p| p.kind == PaneKind::Keybindings)
            .and_then(|p| p.view.clone().downcast::<KeybindingsEditor>().ok())
    }

    /// The editor, when its tab is the one showing.
    fn keybindings_editor_active(&self) -> Option<Entity<KeybindingsEditor>> {
        let in_editor = self
            .active_document()
            .and_then(|d| d.pane.as_ref())
            .is_some_and(|p| p.kind == PaneKind::Keybindings);
        in_editor.then(|| self.keybindings_editor_view()).flatten()
    }

    /// The Keyboard Shortcuts editor, while its `when` cell is being edited.
    pub(crate) fn keybindings_when_editing_view(
        &self,
        cx: &App,
    ) -> Option<Entity<KeybindingsEditor>> {
        self.keybindings_editor_active()
            .filter(|v| v.read(cx).kb_focus == KbFocus::When)
    }

    /// The table has the focus: it is the list the `list.*` commands act on.
    pub(crate) fn keybindings_table_focused(&self, cx: &App) -> bool {
        self.keybindings_editor_active()
            .is_some_and(|v| v.read(cx).kb_focus == KbFocus::Table)
    }

    /// `inKeybindings` and the keys of the focused part of the editor.
    pub(crate) fn write_keybindings_context(&self, keys: &mut ContextKeys, cx: &App) {
        let view = self.keybindings_editor_active();
        let (focus, selected, has_value) = view
            .as_ref()
            .map(|v| {
                let ed = v.read(cx);
                (
                    ed.kb_focus,
                    ed.selected.is_some(),
                    !ed.search.read(cx).text().is_empty(),
                )
            })
            .unwrap_or_default();
        keys.set_bool("inKeybindings", view.is_some());
        keys.set_bool("inKeybindingsSearch", focus == KbFocus::Search);
        keys.set_bool(
            "keybindingFocus",
            selected && matches!(focus, KbFocus::Table | KbFocus::When),
        );
        keys.set_bool("whenFocus", focus == KbFocus::When);
        // The `when` suggestions are the bundle's suggest widget: its keys apply while they show.
        let suggesting = view
            .as_ref()
            .map(|v| v.read(cx).when_suggestions(cx).len())
            .unwrap_or(0);
        if focus == KbFocus::When && suggesting > 0 {
            for key in [
                "suggestWidgetVisible",
                "suggestWidgetHasFocusedSuggestion",
                "suggestionMakesTextEdit",
                "acceptSuggestionOnEnter",
                "textInputFocus",
            ] {
                keys.set_bool(key, true);
            }
            keys.set_bool("suggestWidgetMultipleSuggestions", suggesting > 1);
        }
        keys.set_bool("keybindingsSearchHasValue", has_value);
    }

    /// The define widget or Record Keys takes the keys.
    pub fn keybindings_capturing(&self, window: &Window, cx: &App) -> bool {
        self.keybindings_editor_active()
            .is_some_and(|v| v.read(cx).capturing(window, cx))
    }

    pub(crate) fn keybindings_capture(
        &mut self,
        ks: &gpui::Keystroke,
        candidates: &[nv_keymap::KeyChord],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.keybindings_editor_view() else {
            return;
        };
        let effect = view.update(cx, |ed, cx| ed.capture(ks, candidates, window, cx));
        if let Some(effect) = effect {
            self.run_keybinding_effect(effect, window, cx);
        }
        cx.notify();
    }

    /// A `list.*` command while the table has the focus.
    pub(crate) fn keybindings_list_command(
        &mut self,
        command: ListCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.keybindings_editor_view() else {
            return;
        };
        match command {
            ListCommand::Move(mv) => view.update(cx, |ed, cx| ed.move_selection(mv, window, cx)),
            ListCommand::Select => {
                view.update(cx, |ed, cx| ed.open_widget(WidgetMode::Define, window, cx))
            }
            _ => {}
        }
        cx.notify();
    }

    /// A `keybindings.editor.*` command: acts on the Keyboard Shortcuts editor.
    pub(crate) fn keybindings_action(
        &mut self,
        action: KeybindingsAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.keybindings_editor_view() else {
            return;
        };
        let effect = view.update(cx, |ed, cx| ed.action(action, window, cx));
        if let Some(effect) = effect {
            self.run_keybinding_effect(effect, window, cx);
        }
        cx.notify();
    }

    /// Write a change to `keybindings.json`; a refusal is shown, and the table shows the file
    /// as it is.
    #[doc(hidden)]
    pub fn run_keybinding_effect(
        &mut self,
        (edit, reveal): Effect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.edit_keybindings(edit, window, cx) {
            Ok(()) => self.sync_keybindings_editor(reveal, cx),
            Err(text) => self.show_error(text),
        }
        cx.notify();
    }

    /// Hand the Keyboard Shortcuts editor (when one is open) the keybindings as they are now.
    pub fn sync_keybindings_editor(&mut self, reveal: Option<String>, cx: &mut Context<Self>) {
        let Some(view) = self.keybindings_editor_view() else {
            return;
        };
        let model = Rc::new(self.keybindings_model(cx));
        view.update(cx, |ed, cx| ed.set_model(model, reveal, cx));
    }
}
