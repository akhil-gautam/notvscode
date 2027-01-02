//! The status bar's entries (VS Code's `StatusbarService.addEntry(entry, id, alignment,
//! priority)`, `StatusbarViewModel` and `StatusbarPart.getContextMenuActions`): each item is
//! a [`StatusEntry`] with an id, an alignment, a priority, a command and a tooltip. The bar
//! is rebuilt from live state every frame ([`Workbench::status_entries`]), so nothing is
//! kept in step by hand. A larger priority is further left on both sides; the user's hidden
//! entries are a JSON array of ids in `storage.json` (`workbench.statusbar.hidden`).
use crate::{
    commands::{is_registered, register_on_workbench},
    folder::{self, update_storage},
    globals::{AppHandler, KeymapGlobal},
    workbench::Workbench,
};
use crate::{globals::ThemeExt, layout as l, theme_ext::color};
use gpui::{
    AnyElement, App, Context, Hsla, MouseButton, MouseDownEvent, SharedString, Window, div,
    prelude::*, px,
};
use nv_command::Registry;
use nv_icons::{Icon, icon};
use std::collections::BTreeSet;

/// Which end of the bar an entry sits at (`StatusbarAlignment`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
}

/// An entry's colours (`kind`): `standard` has none of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Standard,
    Warning,
    Error,
    Prominent,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StatusEntry {
    pub id: &'static str,
    /// What the hide menu calls it.
    pub name: &'static str,
    pub align: Align,
    /// Larger is further left, on both sides.
    pub priority: f64,
    /// With `$(icon)` codes.
    pub text: String,
    pub tooltip: Option<String>,
    /// Run on a click; the entry is plain text while the command is not registered.
    pub command: Option<&'static str>,
    pub kind: Kind,
}

/// A piece of an entry's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextPart {
    Text(String),
    Icon(String),
}

/// A row of the status bar's context menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuRow {
    Command {
        label: String,
        id: String,
    },
    Toggle {
        label: String,
        id: String,
        checked: bool,
    },
    Separator,
    Hide {
        label: String,
        id: String,
    },
}

/// `StatusbarViewModel.HIDDEN_ENTRIES_KEY`.
pub const HIDDEN_ENTRIES_KEY: &str = "workbench.statusbar.hidden";
/// `hideStatusBar` (nls): the menu's first row, which runs [`TOGGLE_VISIBILITY`].
const HIDE_STATUS_BAR: &str = "Hide Status Bar";
pub const TOGGLE_VISIBILITY: &str = "workbench.action.toggleStatusbarVisibility";
/// Menu ids of the per-entry rows: the entry id follows.
pub const MENU_TOGGLE: &str = "statusbar.toggleEntry:";
pub const MENU_HIDE: &str = "statusbar.hideEntry:";

#[derive(Default)]
pub struct StatusBarModel {
    /// Insertion order.
    entries: Vec<StatusEntry>,
    hidden: BTreeSet<String>,
}

impl StatusBarModel {
    /// Adds an entry, or replaces the one with the same id where it is.
    pub fn set(&mut self, e: StatusEntry) {
        match self.entries.iter_mut().find(|x| x.id == e.id) {
            Some(slot) => *slot = e,
            None => self.entries.push(e),
        }
    }

    pub fn remove(&mut self, id: &str) {
        self.entries.retain(|e| e.id != id);
    }

    /// One side's entries that are not hidden, by priority descending; ties keep insertion
    /// order (`compareEntries`).
    pub fn visible(&self, align: Align) -> Vec<&StatusEntry> {
        let mut side: Vec<&StatusEntry> = self
            .entries
            .iter()
            .filter(|e| e.align == align && !self.hidden.contains(e.id))
            .collect();
        side.sort_by(|a, b| b.priority.total_cmp(&a.priority));
        side
    }

    pub fn is_hidden(&self, id: &str) -> bool {
        self.hidden.contains(id)
    }

    pub fn set_hidden(&mut self, id: &str, hidden: bool) {
        if hidden {
            self.hidden.insert(id.to_string());
        } else {
            self.hidden.remove(id);
        }
    }

    pub fn hidden_json(&self) -> String {
        serde_json::to_string(&self.hidden).unwrap_or_else(|_| "[]".into())
    }

    /// Reads `hidden_json`'s array; anything else means no hidden entries.
    pub fn load_hidden(&mut self, json: &str) {
        self.hidden = match serde_json::from_str::<serde_json::Value>(json) {
            Ok(serde_json::Value::Array(items)) => items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
            _ => BTreeSet::new(),
        };
    }

    fn set_hidden_ids(&mut self, ids: &[String]) {
        self.hidden = ids.iter().cloned().collect();
    }

    /// Every entry, hidden or not: the left side first, each side by priority.
    fn sorted(&self) -> Vec<&StatusEntry> {
        let mut all: Vec<&StatusEntry> = [Align::Left, Align::Right]
            .into_iter()
            .flat_map(|align| {
                let mut side: Vec<&StatusEntry> =
                    self.entries.iter().filter(|e| e.align == align).collect();
                side.sort_by(|a, b| b.priority.total_cmp(&a.priority));
                side
            })
            .collect();
        all.dedup_by_key(|e| e.id);
        all
    }

    /// The right-click menu: Hide Status Bar, a checkable row per entry, and, when the click
    /// landed on an entry, its own Hide row.
    pub fn context_menu(&self, clicked: Option<&str>) -> Vec<MenuRow> {
        let mut rows = vec![
            MenuRow::Command {
                label: HIDE_STATUS_BAR.into(),
                id: TOGGLE_VISIBILITY.into(),
            },
            MenuRow::Separator,
        ];
        rows.extend(self.sorted().into_iter().map(|e| MenuRow::Toggle {
            label: e.name.into(),
            id: e.id.into(),
            checked: !self.hidden.contains(e.id),
        }));
        if let Some(entry) = clicked.and_then(|id| self.entries.iter().find(|e| e.id == id)) {
            rows.push(MenuRow::Separator);
            rows.push(MenuRow::Hide {
                label: format!("Hide '{}'", entry.name),
                id: entry.id.into(),
            });
        }
        rows
    }
}

/// Splits `$(name)` icon codes from the text around them. A code is `$(` + letters, digits,
/// `-` or `~` + `)`; anything else stays text.
pub fn parse_icon_text(text: &str) -> Vec<TextPart> {
    let mut parts = Vec::new();
    let mut plain = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("$(") {
        plain.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        let name_len = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '~'))
            .unwrap_or(after.len());
        if name_len > 0 && after[name_len..].starts_with(')') {
            if !plain.is_empty() {
                parts.push(TextPart::Text(std::mem::take(&mut plain)));
            }
            parts.push(TextPart::Icon(after[..name_len].to_string()));
            rest = &after[name_len + 1..];
        } else {
            plain.push_str("$(");
            rest = after;
        }
    }
    plain.push_str(rest);
    if !plain.is_empty() {
        parts.push(TextPart::Text(plain));
    }
    parts
}

/// The problems entry's tooltip (`getMarkersTooltip`): the non-zero counts, or "No Problems".
pub fn problems_tooltip(errors: usize, warnings: usize, infos: usize) -> String {
    let parts: Vec<String> = [(errors, "Errors"), (warnings, "Warnings"), (infos, "Infos")]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, label)| format!("{label}: {n}"))
        .collect();
    if parts.is_empty() {
        "No Problems".to_string()
    } else {
        parts.join(", ")
    }
}

/// What a click on an entry's menu row asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuAction<'a> {
    Toggle(&'a str),
    Hide(&'a str),
}

/// The per-entry rows carry their action in their id.
pub fn parse_menu_id(id: &str) -> Option<MenuAction<'_>> {
    id.strip_prefix(MENU_TOGGLE)
        .map(MenuAction::Toggle)
        .or_else(|| id.strip_prefix(MENU_HIDE).map(MenuAction::Hide))
}

/// The window's status bar state beyond its entries.
pub struct StatusState {
    /// `workbench.statusBar.visible`.
    pub visible: bool,
    /// The setting's value when it was last looked at, to notice a change of it (and only it).
    setting_seen: Option<bool>,
    setting_revision: u64,
}

impl Default for StatusState {
    fn default() -> Self {
        Self {
            visible: true,
            setting_seen: None,
            setting_revision: u64::MAX,
        }
    }
}

impl Workbench {
    /// The bar's whole content, built from live state.
    pub fn status_entries(&self, cx: &App) -> StatusBarModel {
        let mut model = StatusBarModel::default();
        model.set_hidden_ids(
            &folder::storage(cx)
                .map(|s| s.status_hidden.clone())
                .unwrap_or_default(),
        );
        model.set(StatusEntry {
            id: "status.host",
            name: "Remote Host",
            align: Align::Left,
            priority: f64::INFINITY,
            text: "$(remote)".into(),
            tooltip: Some("Open a Remote Window".into()),
            command: Some("workbench.action.remote.showMenu"),
            kind: Kind::Standard,
        });
        if let Some(trust) = crate::trust::status_entry(self) {
            // VS Code places it relative to `status.host` ("right after the remote item").
            model.set(StatusEntry {
                id: "status.workspaceTrust",
                name: trust.name,
                align: Align::Left,
                priority: f64::MAX,
                text: trust.text,
                tooltip: Some(trust.tooltip),
                command: Some(trust.command),
                kind: Kind::Prominent,
            });
        }
        if let Some((icon, label)) = self.scm_branch() {
            model.set(StatusEntry {
                id: "status.scm.0",
                name: "Source Control",
                align: Align::Left,
                priority: 10000.,
                text: format!("$({}) {label}", icon.name()),
                tooltip: Some("Checkout Branch/Tag...".into()),
                command: Some("git.checkout"),
                kind: Kind::Standard,
            });
        }
        if let Some(item) = self.scm_sync_item() {
            model.set(StatusEntry {
                id: "status.scm.1",
                name: "Git Sync",
                align: Align::Left,
                // Right after the checkout item (`Zm.commands`: checkout, then sync).
                priority: 9999.,
                text: item.text.clone(),
                tooltip: Some(item.tooltip.clone()),
                command: item.command,
                kind: Kind::Standard,
            });
        }
        let counts = self.problem_counts();
        let mut text = format!(
            "$(error) {} $(warning) {}",
            nv_lsp::pack_number(counts.errors),
            nv_lsp::pack_number(counts.warnings)
        );
        if counts.infos > 0 {
            text.push_str(&format!(" $(info) {}", nv_lsp::pack_number(counts.infos)));
        }
        model.set(StatusEntry {
            id: "status.problems",
            name: "Problems",
            align: Align::Left,
            priority: 50.,
            text,
            tooltip: Some(problems_tooltip(
                counts.errors,
                counts.warnings,
                counts.infos,
            )),
            command: Some("workbench.actions.view.toggleProblems"),
            kind: Kind::Standard,
        });
        let message = crate::keys::pending_chord_status(&cx.global::<KeymapGlobal>().pending)
            .or_else(|| self.keybindings_message.clone())
            .or_else(|| self.lsp_notice(cx));
        if let Some(text) = message {
            model.set(StatusEntry {
                id: "status.message",
                name: "Status Message",
                align: Align::Left,
                priority: f64::NEG_INFINITY,
                text,
                tooltip: None,
                command: None,
                kind: Kind::Standard,
            });
        }
        for entry in self.editor_status_entries(cx) {
            model.set(entry);
        }
        if let Some(entry) = self.git_blame_status_entry() {
            model.set(entry);
        }
        for entry in self.exthost.on().iter().flat_map(|on| on.screen.entries()) {
            model.set(entry);
        }
        model.set(self.bell_entry());
        model
    }

    /// Whether the entry `id` of the current bar runs something when clicked: its command is
    /// registered (otherwise it is plain text, never an inert control).
    pub fn status_entry_is_clickable(&self, id: &str, cx: &App) -> bool {
        let model = self.status_entries(cx);
        [Align::Left, Align::Right]
            .into_iter()
            .flat_map(|a| model.visible(a))
            .find(|e| e.id == id)
            .is_some_and(|e| entry_is_clickable(e, cx))
    }

    /// A click on the entry `id`: runs its command, when registered.
    pub fn click_status_entry(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let model = self.status_entries(cx);
        let command = [Align::Left, Align::Right]
            .into_iter()
            .flat_map(|a| model.visible(a))
            .find(|e| e.id == id)
            .filter(|e| entry_is_clickable(e, cx))
            .and_then(|e| e.command);
        match command {
            Some(crate::exthost_screen::STATUS_COMMAND) => {
                self.exthost_status_clicked(id, window, cx);
            }
            Some(command) => self.run_command(command, window, cx),
            None => {}
        }
    }

    /// Hides or shows an entry and remembers it (`StatusbarViewModel.hide` / `show`).
    pub fn set_status_entry_hidden(&mut self, id: &str, hidden: bool, cx: &mut Context<Self>) {
        let id = id.to_string();
        update_storage(cx, move |s| {
            s.status_hidden.retain(|h| *h != id);
            if hidden {
                s.status_hidden.push(id);
            }
        });
        cx.notify();
    }

    /// `StatusbarPart.showContextMenu`: the menu for a right click at `position`, on entry
    /// `clicked` or on the bar itself.
    pub(crate) fn show_status_bar_menu(
        &mut self,
        clicked: Option<&'static str>,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::context_menus::{MenuTarget, Restore, pointer_anchor};
        use nv_widgets::context_menu::Entry;
        let rows = self.status_entries(cx).context_menu(clicked);
        let entries = rows
            .into_iter()
            .map(|row| match row {
                MenuRow::Command { label, id } => Entry::item(id, label),
                MenuRow::Toggle { label, id, checked } => {
                    Entry::item(format!("{MENU_TOGGLE}{id}"), label).checked(checked)
                }
                MenuRow::Separator => Entry::Separator,
                MenuRow::Hide { label, id } => Entry::item(format!("{MENU_HIDE}{id}"), label),
            })
            .collect();
        self.present_context_menu(
            entries,
            pointer_anchor(position),
            nv_command::Args::none(),
            Restore::Previous,
            MenuTarget::Global,
            window,
            cx,
        );
    }

    /// A chosen per-entry row of the status bar menu.
    pub(crate) fn run_status_menu_action(
        &mut self,
        action: MenuAction<'_>,
        cx: &mut Context<Self>,
    ) {
        match action {
            MenuAction::Toggle(id) => {
                let hidden =
                    folder::storage(cx).is_some_and(|s| s.status_hidden.iter().any(|h| h == id));
                self.set_status_entry_hidden(id, !hidden, cx);
            }
            MenuAction::Hide(id) => self.set_status_entry_hidden(id, true, cx),
        }
    }

    /// `statusBarVisible`.
    pub fn status_bar_visible(&self) -> bool {
        self.status.visible
    }

    /// `workbench.action.toggleStatusbarVisibility`: VS Code flips `workbench.statusBar.visible`;
    /// here the window flips, and the user's `settings.json` follows when one is loaded.
    pub fn toggle_status_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Inside Zen Mode the toggle acts on what is shown, and the user's choice follows it.
        let shown = self.status_bar_shown();
        self.status.visible = !shown;
        if let Some(zen) = &mut self.zen {
            zen.status_bar_hidden = shown;
        }
        let value = self.status.visible;
        // The write re-applies the settings, which finds the setting already agreeing. A write
        // that failed changed nothing, so what was seen stays and a later settings change
        // does not undo the toggle.
        let seen = self.status.setting_seen;
        self.status.setting_seen = Some(self.status.visible);
        if self
            .write_user_setting("workbench.statusBar.visible", value.into(), window, cx)
            .is_ok()
        {
            self.status.setting_revision = u64::MAX;
        } else {
            self.status.setting_seen = seen;
        }
        cx.notify();
    }

    /// Follows `workbench.statusBar.visible` when it changed (looked at only when the settings
    /// did, by revision).
    pub(crate) fn sync_status_bar_setting(&mut self) {
        let revision = self.settings.revision();
        if revision == self.status.setting_revision {
            return;
        }
        self.status.setting_revision = revision;
        let value = self
            .settings
            .value("workbench.statusBar.visible")
            .and_then(|v| v.as_bool());
        if value != self.status.setting_seen {
            self.status.setting_seen = value;
            self.status.visible = value.unwrap_or(true);
        }
    }
}

/// The colours an entry is drawn with.
pub(crate) struct StatusPalette {
    hover: Hsla,
    standard: Hsla,
    kinds: [(Hsla, Hsla); 3],
}

impl StatusPalette {
    pub(crate) fn new(foreground: Hsla, cx: &App) -> Self {
        let t = cx.theme();
        let pair = |name: &str| {
            (
                color(t, &format!("statusBarItem.{name}Background")),
                color(t, &format!("statusBarItem.{name}Foreground")),
            )
        };
        Self {
            hover: color(t, "statusBarItem.hoverBackground"),
            standard: foreground,
            kinds: [pair("warning"), pair("error"), pair("prominent")],
        }
    }

    /// An entry's background and text colour: its kind's pair, or the bar's text.
    fn of(&self, kind: Kind) -> (Option<Hsla>, Hsla) {
        let [warning, error, prominent] = self.kinds;
        match kind {
            Kind::Standard => (None, self.standard),
            Kind::Warning => (Some(warning.0), warning.1),
            Kind::Error => (Some(error.0), error.1),
            Kind::Prominent => (Some(prominent.0), prominent.1),
        }
    }
}

/// The `debug_selector` of an entry's content, which tests (and the old tests) click.
fn content_selector(id: &str) -> String {
    match id {
        "status.problems" => "status-problems",
        "status.scm.0" => "status-branch",
        "status.scm.1" => "status-sync",
        "status.workspaceTrust" => "status-restricted-mode",
        other => other,
    }
    .to_string()
}

/// An icon's codicon id and whether it turns: `sync~spin` is `("sync", true)`
/// (`.codicon-modifier-spin`); another modifier draws the icon still.
pub(crate) fn icon_modifier(name: &str) -> (&str, bool) {
    match name.split_once('~') {
        Some((base, modifier)) => (base, modifier == "spin"),
        None => (name, false),
    }
}

/// The `debug_selector` of an icon in an entry's text.
fn icon_selector(name: &str) -> String {
    match name {
        "remote" => "status-remote-icon".into(),
        "error" => "status-errors-icon".into(),
        "warning" => "status-warnings-icon".into(),
        "info" => "status-infos-icon".into(),
        "bell" => "status-bell-icon".into(),
        n if n.starts_with("git-branch") || n == "git-commit" => "status-branch-icon".into(),
        n => format!("status-icon-{n}"),
    }
}

impl Workbench {
    /// One entry of the bar: the item box (`item_pad`), then its label box (`margin`, `pad`),
    /// which is what `selector` names, hovers, takes the click and the right click.
    pub(crate) fn render_status_item(
        &self,
        entry: &StatusEntry,
        selector: String,
        (item_pad, margin, pad): ((f32, f32), f32, (f32, f32)),
        palette: &StatusPalette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let (background, fg) = palette.of(entry.kind);
        let id = entry.id;
        let clickable = entry_is_clickable(entry, cx);
        let content = div()
            .debug_selector({
                let selector = content_selector(id);
                move || selector.clone()
            })
            .flex()
            .items_center()
            .children(
                parse_icon_text(&entry.text)
                    .into_iter()
                    .map(|part| match part {
                        TextPart::Text(text) => SharedString::from(text).into_any_element(),
                        // `$(sync~spin)` turns (`.codicon-modifier-spin`).
                        TextPart::Icon(name) => {
                            let (base, spin) = icon_modifier(&name);
                            match Icon::by_name(base) {
                                Some(i) => {
                                    let selector = icon_selector(&name);
                                    spin.then(|| {
                                        nv_icons::spinning_icon(
                                            i,
                                            px(l::STATUS_ICON),
                                            fg,
                                            SharedString::from(format!("{selector}-spin")),
                                        )
                                    })
                                    .flatten()
                                    .unwrap_or_else(|| icon(i, px(l::STATUS_ICON), fg))
                                    .debug_selector(move || selector.clone())
                                    .into_any_element()
                                }
                                None => SharedString::from(format!("$({name})")).into_any_element(),
                            }
                        }
                    }),
            );
        let hover = palette.hover;
        let tooltip = entry.tooltip.clone();
        div()
            .h_full()
            .pl(px(item_pad.0))
            .pr(px(item_pad.1))
            .child(
                div()
                    .id(SharedString::from(id))
                    .debug_selector(move || selector)
                    .h_full()
                    .mx(px(margin))
                    .pl(px(pad.0))
                    .pr(px(pad.1))
                    .flex()
                    .items_center()
                    .text_color(fg)
                    .when_some(background, |d, bg| d.bg(bg))
                    .when(clickable, |d| {
                        d.cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(move |wb, _, window, cx| {
                                wb.click_status_entry(id, window, cx)
                            }))
                    })
                    .when_some(tooltip, |d, tip| {
                        d.tooltip(move |_, cx| {
                            cx.new(|_| crate::code_actions::ReasonTip(tip.clone()))
                                .into()
                        })
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |wb, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            wb.show_status_bar_menu(Some(id), ev.position, window, cx);
                        }),
                    )
                    .child(content),
            )
            .into_any_element()
    }
}

fn entry_is_clickable(entry: &StatusEntry, cx: &App) -> bool {
    let extension = crate::exthost_screen::STATUS_COMMAND;
    entry
        .command
        .is_some_and(|c| c == extension || is_registered(cx, c))
}

/// The status bar's own commands.
pub(crate) fn register_status_commands(reg: &mut Registry<AppHandler>) {
    register_on_workbench(
        reg,
        TOGGLE_VISIBILITY,
        "Toggle Status Bar Visibility",
        Some("View"),
        |wb, window, cx| wb.toggle_status_bar(window, cx),
    );
    // The problems entry's command: the Problems panel by visibility, not by focus.
    register_on_workbench(
        reg,
        "workbench.actions.view.toggleProblems",
        "Toggle Problems",
        Some("View"),
        |wb, window, cx| {
            if wb.panel_visible && wb.panel_view == crate::panel::PanelView::Problems {
                wb.hide_panel(window, cx);
            } else {
                wb.toggle_panel_view(crate::panel::PanelView::Problems, window, cx);
            }
        },
    );
}
