//! The pickers and input boxes of extensions, in the app's quick input: `showQuickPick`,
//! `showInputBox`, and the ones an extension keeps and changes (`createQuickPick`,
//! `createInputBox`), called sessions here.
use crate::{
    quick_input::{QuickKind, byte_ranges},
    statusbar::{TextPart, parse_icon_text},
    workbench::Workbench,
};
use gpui::{Context, Window};
use nv_exthost::{Arg, Host, Reply, Responder};
use nv_icons::Icon;
use nv_palette::{DetailPart, Glyph, ItemButton, QuickPickItem};
use nv_workspace::fuzzy;
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, Weak},
};

/// What the sessions are made of, shown or not.
#[derive(Default)]
pub(crate) struct Sessions(HashMap<i64, serde_json::Map<String, Value>>);

/// The quick input while it is an extension's.
pub struct ExtensionPick {
    of: Of,
    options: serde_json::Map<String, Value>,
    /// The item each row is.
    rows: Vec<usize>,
    /// The handles of the ticked items.
    ticked: BTreeSet<i64>,
    /// The text as the extension knows it.
    value: String,
    /// Which answer about the text is the latest (`$validateInput`).
    checks: u64,
    /// What is wrong with the text: it is not accepted.
    wrong: bool,
}

enum Of {
    /// `showQuickPick`, closed without an answer when this is dropped.
    Pick {
        instance: i64,
        answer: Responder,
    },
    /// `showInputBox`.
    Input {
        answer: Responder,
        validate: bool,
    },
    Session(Session),
}

/// A session on screen. Dropped, whoever closed it, its extension hears that it is hidden.
struct Session {
    id: i64,
    host: Weak<Host>,
}

impl Session {
    fn tell(&self, method: &str, rest: Vec<Value>) {
        if let Some(host) = self.host.upgrade() {
            let args = std::iter::once(json!(self.id)).chain(rest).map(Arg::Json);
            drop(host.call("ExtHostQuickOpen", method, args.collect()));
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.tell("$onDidHide", Vec::new());
    }
}

/// The app's glyph for an icon of an extension's, when it is one of the font's.
pub(crate) fn icon_glyph(icon: &Value, size: f32) -> Option<Glyph> {
    let id = icon["id"].as_str()?;
    Some(glyph(nv_icons::codicon(id)?, size))
}

fn glyph(character: char, size: f32) -> Glyph {
    Glyph {
        font_family: nv_icons::FONT_FAMILY.into(),
        character,
        size,
        color: None,
        keeps_color: false,
    }
}

/// `text` with its `$(icon)`s as glyphs.
fn parts(text: &str) -> Vec<DetailPart> {
    let part = |p| match p {
        TextPart::Text(t) => Some(DetailPart::Text(t)),
        TextPart::Icon(name) => {
            let name = name.split('~').next().unwrap_or_default();
            Some(DetailPart::Glyph(glyph(nv_icons::codicon(name)?, 16.)))
        }
    };
    parse_icon_text(text).into_iter().filter_map(part).collect()
}

/// A label's first icon, and its text without any.
fn label(text: &str) -> (Option<Glyph>, String) {
    let parts = parts(text);
    let icon = parts.iter().find_map(|p| match p {
        DetailPart::Glyph(g) => Some(g.clone()),
        DetailPart::Text(_) => None,
    });
    let text = parts.iter().filter_map(|p| match p {
        DetailPart::Text(t) => Some(t.as_str()),
        DetailPart::Glyph(_) => None,
    });
    (icon, text.collect::<String>().trim().to_string())
}

fn button(b: &Value) -> ItemButton {
    let icon = icon_glyph(&b["iconPathDto"], 16.);
    ItemButton {
        glyph: icon.unwrap_or_else(|| glyph(Icon::Ellipsis.glyph(), 16.)),
        tooltip: b["tooltip"].as_str().unwrap_or_default().to_string(),
    }
}

/// The text of a validation message: a string, or one with a severity.
fn message_of(v: &Value) -> Option<(String, bool)> {
    let text = v.as_str().or_else(|| v["content"].as_str())?;
    // `Severity.Error` is 3; a plain string is an error.
    let wrong = v["severity"].as_i64().is_none_or(|s| s == 3);
    (!text.is_empty()).then(|| (text.to_string(), wrong))
}

impl ExtensionPick {
    fn new(of: Of, options: serde_json::Map<String, Value>) -> ExtensionPick {
        let mut pick = ExtensionPick {
            of,
            options,
            rows: Vec::new(),
            ticked: BTreeSet::new(),
            value: String::new(),
            checks: 0,
            wrong: false,
        };
        pick.tick_picked();
        pick
    }

    fn option(&self, name: &str) -> &Value {
        self.options.get(name).unwrap_or(&Value::Null)
    }

    fn items(&self) -> &[Value] {
        self.option("items").as_array().map_or(&[], Vec::as_slice)
    }

    fn is_many(&self) -> bool {
        self.option("canPickMany") == true || self.option("canSelectMany") == true
    }

    fn is_input(&self) -> bool {
        matches!(self.of, Of::Input { .. }) || self.option("type") == "inputBox"
    }

    /// Whether it stays when the focus goes elsewhere.
    pub(crate) fn stays(&self) -> bool {
        self.option("ignoreFocusOut") == true || self.option("ignoreFocusLost") == true
    }

    /// Ticks what the extension says is picked.
    fn tick_picked(&mut self) {
        let picked = self.items().iter().filter(|i| i["picked"] == true);
        self.ticked = picked.filter_map(|i| i["handle"].as_i64()).collect();
    }

    fn handle(&self, row: usize) -> Option<i64> {
        self.items().get(*self.rows.get(row)?)?["handle"].as_i64()
    }

    /// The rows for `query`, and which of the items they are.
    fn filtered(&self, query: &str) -> (Vec<QuickPickItem>, Vec<usize>) {
        let piece = fuzzy::prepare_query(query).piece;
        let words = query.trim().to_lowercase();
        let (mut shown, mut rows) = (Vec::new(), Vec::new());
        let mut group: Option<String> = None;
        for (n, item) in self.items().iter().enumerate() {
            if item["type"] == "separator" {
                group = Some(item["label"].as_str().unwrap_or_default().to_string());
                continue;
            }
            let (inline, text) = label(item["label"].as_str().unwrap_or_default());
            let found = fuzzy::score_label(&text, &piece).map(|(_, h)| h);
            let other = |of: &str, field: &str| {
                let text = item[field].as_str().unwrap_or_default();
                self.option(of) == true && !words.is_empty() && text.to_lowercase().contains(&words)
            };
            let also = item["alwaysShow"] == true
                || other("matchOnDescription", "description")
                || other("matchOnDetail", "detail");
            let Some(highlights) = found.or(also.then(Vec::new)) else {
                continue;
            };
            let some = |field: &str| item[field].as_str().filter(|t| !t.is_empty());
            let description = some("description");
            shown.push(QuickPickItem {
                label_highlights: byte_ranges(&text, &highlights),
                label: text,
                description: description.map(str::to_string),
                description_parts: description.filter(|d| d.contains("$(")).map(parts),
                icon: icon_glyph(&item["iconPathDto"], 16.).or(inline),
                detail: some("detail").map(parts),
                separator: group.take(),
                button: item["buttons"][0]
                    .is_object()
                    .then(|| button(&item["buttons"][0])),
                checked: item["handle"]
                    .as_i64()
                    .is_some_and(|h| self.ticked.contains(&h)),
                ..QuickPickItem::default()
            });
            rows.push(n);
        }
        (shown, rows)
    }

    /// The line under the input.
    fn note(&self) -> Option<String> {
        let prompt = self.option("prompt").as_str().filter(|p| !p.is_empty());
        if let Some((text, _)) = message_of(self.option("validationMessage")) {
            return Some(text);
        }
        if self.is_input() {
            let how = "Press 'Enter' to confirm or 'Escape' to cancel";
            return Some(prompt.map_or(how.to_string(), |p| format!("{p} ({how})")));
        }
        let many = self
            .is_many()
            .then(|| format!("{} Selected", self.ticked.len()));
        let parts: Vec<String> = prompt.map(str::to_string).into_iter().chain(many).collect();
        (!parts.is_empty()).then(|| parts.join(" \u{2014} "))
    }
}

impl Workbench {
    /// Takes a call about a picker or an input box. Gives `to` back when it was none.
    pub(crate) fn exthost_quick(
        &mut self,
        method: &str,
        args: &[Arg],
        to: Responder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let arg = |n: usize| args.get(n).map_or(Value::Null, |a| a.json().clone());
        let object = |v: Value| match v {
            Value::Object(o) => o,
            _ => serde_json::Map::new(),
        };
        match method {
            "$show" => {
                let instance = arg(0).as_i64().unwrap_or(-1);
                let of = Of::Pick {
                    instance,
                    answer: to,
                };
                self.show_extension_pick(ExtensionPick::new(of, object(arg(1))), window, cx);
            }
            "$setItems" => {
                let new = arg(1);
                let Some(pick) = self.extension_pick() else {
                    return;
                };
                if matches!(&pick.of, Of::Pick { instance, .. } if arg(0) == *instance) {
                    pick.options.insert("items".into(), new);
                    pick.tick_picked();
                    self.exthost_quick_rows(None, cx);
                }
            }
            "$setError" => {
                let wanted = arg(0);
                let pick = self.extension_pick();
                let of = pick.map(|p| &p.of);
                if matches!(of, Some(Of::Pick { instance, .. }) if wanted == *instance) {
                    self.close_quick(window, cx);
                }
            }
            "$input" => {
                let of = Of::Input {
                    answer: to,
                    validate: arg(1) == true,
                };
                self.show_extension_pick(ExtensionPick::new(of, object(arg(0))), window, cx);
            }
            "$createOrUpdate" => self.exthost_session(object(arg(0)), window, cx),
            "$dispose" => {
                let id = arg(0).as_i64().unwrap_or(-1);
                if let Some(on) = self.exthost.on_mut() {
                    on.sessions.0.remove(&id);
                }
                if self.shows_session(id) {
                    self.close_quick(window, cx);
                }
            }
            _ => {}
        }
    }

    fn extension_pick(&mut self) -> Option<&mut ExtensionPick> {
        match &mut self.quick.as_mut()?.kind {
            QuickKind::Extension(pick) => Some(pick),
            _ => None,
        }
    }

    fn shows_session(&mut self, id: i64) -> bool {
        let pick = self.extension_pick();
        matches!(pick.map(|p| &p.of), Some(Of::Session(s)) if s.id == id)
    }

    /// `$createOrUpdate`: what is not in `new` stays as it was, and `null` is the default.
    fn exthost_session(
        &mut self,
        new: serde_json::Map<String, Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = new.get("id").and_then(Value::as_i64).unwrap_or(-1);
        let Some(on) = self.exthost.on_mut() else {
            return;
        };
        let all = on.sessions.0.entry(id).or_default();
        all.extend(new.clone());
        let (all, host) = (all.clone(), Arc::downgrade(&on.host));
        let visible = new.get("visible").and_then(Value::as_bool);
        if !self.shows_session(id) {
            if visible == Some(true) {
                let of = Of::Session(Session { id, host });
                self.show_extension_pick(ExtensionPick::new(of, all), window, cx);
            }
            return;
        }
        if visible == Some(false) {
            return self.close_quick(window, cx);
        }
        if let Some(pick) = self.extension_pick() {
            pick.options = all;
            if new.contains_key("items") {
                pick.tick_picked();
            }
        }
        self.exthost_quick_changed(&new, cx);
    }

    fn show_extension_pick(
        &mut self,
        pick: ExtensionPick,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = pick.is_input();
        let options = pick.options.clone();
        let placeholder = ["placeHolder", "placeholder"]
            .iter()
            .find_map(|n| pick.option(n).as_str())
            .unwrap_or_default()
            .to_string();
        self.show_quick(&placeholder, QuickKind::Extension(pick), window, cx);
        if let Some(q) = &self.quick {
            q.picker.update(cx, |p, cx| {
                p.set_input_box(input, cx);
                p.set_masked(options.get("password") == Some(&json!(true)), cx);
            });
        }
        self.exthost_quick_changed(&options, cx);
    }

    /// Draws what is in `new`, of the open picker's options.
    fn exthost_quick_changed(
        &mut self,
        new: &serde_json::Map<String, Value>,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = self.quick.as_ref().map(|q| q.picker.clone()) else {
            return;
        };
        let Some(pick) = self.extension_pick() else {
            return;
        };
        let title = pick.option("title").as_str().filter(|t| !t.is_empty());
        let title = title.map(str::to_string);
        let buttons = pick.option("buttons").as_array();
        let buttons = buttons.into_iter().flatten().map(button).collect();
        let tick = pick.is_many().then(|| glyph(Icon::Check.glyph(), 12.));
        let shown = message_of(pick.option("validationMessage"));
        pick.wrong = shown.is_some_and(|(_, wrong)| wrong);
        let value = new.get("value").and_then(Value::as_str).map(str::to_string);
        if let Some(value) = &value {
            // The extension's own text is no news to it.
            pick.value = value.clone();
        }
        let active = new.get("activeItems").and_then(|a| a[0].as_i64());
        if let Some(all) = new.get("selectedItems").and_then(Value::as_array) {
            pick.ticked = all.iter().filter_map(Value::as_i64).collect();
        }
        picker.update(cx, |p, cx| {
            p.set_title(title, buttons, cx);
            p.set_many(tick, cx);
            if let Some(text) = new.get("placeholder").and_then(Value::as_str) {
                p.set_placeholder(text.to_string(), cx);
            }
            if let Some(value) = value.filter(|v| *v != p.query(cx)) {
                let chosen = new.get("valueSelection").filter(|s| s.is_array());
                // Whole, if it does not say otherwise (`valueSelection` counts UTF-16; a start
                // is all there is here).
                let from = chosen.and_then(|s| s[0].as_u64()).unwrap_or(0) as usize;
                let from = value
                    .char_indices()
                    .nth(from)
                    .map_or(value.len(), |(i, _)| i);
                p.set_query(value, cx);
                p.select_query_from(from, cx);
            }
        });
        self.exthost_quick_rows(active, cx);
    }

    /// The rows for the text in the box. The active item stays, unless `active` is another.
    pub(crate) fn exthost_quick_rows(&mut self, active: Option<i64>, cx: &mut Context<Self>) {
        let Some(picker) = self.quick.as_ref().map(|q| q.picker.clone()) else {
            return;
        };
        let (query, at) = (picker.read(cx).query(cx), picker.read(cx).active());
        let Some(pick) = self.extension_pick() else {
            return;
        };
        let active = active.or_else(|| at.and_then(|row| pick.handle(row)));
        let (items, rows) = pick.filtered(&query);
        pick.rows = rows;
        let row = active.and_then(|h| (0..pick.rows.len()).find(|r| pick.handle(*r) == Some(h)));
        let (input, note) = (pick.is_input(), pick.note());
        picker.update(cx, |p, cx| {
            if !input {
                p.set_items(items, Some(row.unwrap_or(0)), cx);
            }
            p.set_message(note, cx);
        });
    }

    /// The user typed.
    pub(crate) fn exthost_quick_typed(&mut self, text: &str, cx: &mut Context<Self>) {
        let window = self.window;
        let Some(pick) = self.extension_pick() else {
            return;
        };
        if pick.value != text {
            pick.value = text.to_string();
            pick.checks += 1;
            let check = pick.checks;
            match &pick.of {
                Of::Session(s) => s.tell("$onDidChangeValue", vec![json!(text)]),
                Of::Input { validate: true, .. } => {
                    // Until the answer is here the text counts as it did before.
                    let args = vec![Arg::Json(json!(text))];
                    let call = self
                        .exthost
                        .on()
                        .map(|on| on.host.call("ExtHostQuickOpen", "$validateInput", args));
                    cx.spawn(async move |this, cx| {
                        let Some(call) = call else {
                            return;
                        };
                        let answer = match call.await {
                            Ok(Reply::Json(answer)) => answer,
                            Ok(_) => Value::Null,
                            Err(_) => return,
                        };
                        let show = move |wb: &mut Workbench, cx: &mut Context<Workbench>| {
                            let Some(pick) = wb.extension_pick().filter(|p| p.checks == check)
                            else {
                                return;
                            };
                            pick.wrong = message_of(&answer).is_some_and(|(_, wrong)| wrong);
                            pick.options.insert("validationMessage".into(), answer);
                            wb.exthost_quick_rows(None, cx);
                        };
                        crate::documents::update_workbench_app(&this, window, cx, show).await;
                    })
                    .detach();
                }
                _ => {}
            }
        }
        self.exthost_quick_rows(None, cx);
    }

    /// Another row is the active one.
    pub(crate) fn exthost_quick_active(&mut self, row: usize) {
        let Some(pick) = self.extension_pick() else {
            return;
        };
        let Some(handle) = pick.handle(row) else {
            return;
        };
        match &pick.of {
            Of::Session(s) => s.tell("$onDidChangeActive", vec![json!([handle])]),
            Of::Pick { .. } => {
                if let Some(on) = self.exthost.on() {
                    on.tell("ExtHostQuickOpen", "$onItemSelected", vec![json!(handle)]);
                }
            }
            Of::Input { .. } => {}
        }
    }

    /// Row `row` was clicked where several can be picked.
    pub(crate) fn exthost_quick_toggled(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(pick) = self.extension_pick() else {
            return;
        };
        let Some(handle) = pick.handle(row) else {
            return;
        };
        if !pick.ticked.remove(&handle) {
            pick.ticked.insert(handle);
        }
        if let Of::Session(s) = &pick.of {
            s.tell("$onDidChangeSelection", vec![json!(pick.ticked)]);
        }
        self.exthost_quick_rows(Some(handle), cx);
    }

    /// Enter, or a click on `row`. A session stays until its extension hides it.
    pub(crate) fn exthost_quick_accepted(
        &mut self,
        row: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pick) = self.extension_pick() else {
            return;
        };
        let handle = row.and_then(|r| pick.handle(r));
        if let Of::Session(s) = &pick.of {
            if let Some(handle) = handle {
                s.tell("$onDidChangeSelection", vec![json!([handle])]);
            }
            return s.tell("$onDidAccept", Vec::new());
        }
        if pick.wrong {
            return;
        }
        // Closed first: the extension may open the next one at once.
        let Some(quick) = self.take_quick(window, cx) else {
            return;
        };
        let QuickKind::Extension(pick) = quick else {
            return;
        };
        let (many, ticked) = (pick.is_many(), json!(pick.ticked));
        match pick.of {
            Of::Pick { answer, .. } if many => answer.reply(Reply::Json(ticked)),
            Of::Pick { answer, .. } => {
                answer.reply(handle.map_or(Reply::Empty, |h| Reply::Json(json!(h))));
            }
            Of::Input { answer, .. } => answer.reply(Reply::Json(json!(pick.value))),
            Of::Session(_) => {}
        }
    }

    /// A button of the title bar (`row` is `None`) or of a row was clicked.
    pub(crate) fn exthost_quick_button(&mut self, row: Option<usize>, button: usize) {
        let Some(pick) = self.extension_pick() else {
            return;
        };
        let Of::Session(s) = &pick.of else {
            return;
        };
        let handle = |buttons: &Value| buttons[button]["handle"].as_i64();
        match row {
            None => {
                if let Some(h) = handle(pick.option("buttons")) {
                    s.tell("$onDidTriggerButton", vec![json!(h)]);
                }
            }
            Some(row) => {
                let item = pick.rows.get(row).and_then(|n| pick.items().get(*n));
                let Some(item) = item else {
                    return;
                };
                if let Some(h) = handle(&item["buttons"]) {
                    let args = vec![item["handle"].clone(), json!(h)];
                    s.tell("$onDidTriggerItemButton", args);
                }
            }
        }
    }
}
