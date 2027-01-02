//! What extensions keep on screen: status bar items and the progress of their work.
use crate::{
    extension_commands::intern,
    statusbar::{Align, Kind, StatusEntry},
    workbench::Workbench,
};
use gpui::{App, Context};
use nv_exthost::Arg;
use nv_workspace::notifications::{Action, ActionRun, NotificationId, Progress, Severity, Source};
use serde_json::{Value, json};
use std::{collections::BTreeMap, time::Duration};

/// The command of an extension's status bar item: what it really runs, with its arguments, is
/// the extension's own ([`Workbench::exthost_status_clicked`]).
pub(crate) const STATUS_COMMAND: &str = "notvscode.extensions.statusItem";
/// Work that is done sooner than this shows no progress.
const DELAY: Duration = Duration::from_millis(150);
/// `ProgressLocation`.
const WINDOW: i64 = 10;
const NOTIFICATION: i64 = 15;

#[derive(Default)]
pub(crate) struct Screen {
    status: Vec<Item>,
    work: BTreeMap<i64, Work>,
}

/// A status bar item.
struct Item {
    /// The extension's number for it.
    handle: String,
    entry: StatusEntry,
    command: Option<(String, Vec<Value>)>,
}

/// Something an extension is busy with.
struct Work {
    place: i64,
    title: String,
    message: String,
    source: Option<Source>,
    can_stop: bool,
    /// In percent, once it was told.
    done: Option<f64>,
    /// The [`DELAY`] is over.
    due: bool,
    note: Option<NotificationId>,
}

impl Work {
    fn text(&self) -> String {
        match (&*self.title, &*self.message) {
            (title, "") => title.to_string(),
            ("", message) => message.to_string(),
            (title, message) => format!("{title}: {message}"),
        }
    }

    fn progress(&self) -> Progress {
        match self.done {
            Some(done) => Progress::Total {
                total: 100,
                worked: done.clamp(0.0, 100.0) as u64,
            },
            None => Progress::Infinite,
        }
    }
}

fn text(v: &Value) -> Option<String> {
    let text = v.as_str().or_else(|| v["value"].as_str());
    text.filter(|t| !t.is_empty()).map(str::to_string)
}

impl Screen {
    /// `$setEntry`.
    fn set(&mut self, arg: impl Fn(usize) -> Value) {
        let handle = arg(0).as_str().unwrap_or_default().to_string();
        let background = arg(9)["id"].as_str().map(str::to_string);
        let left = arg(10) == true;
        let entry = StatusEntry {
            id: intern(&format!("ext:{}", arg(1).as_str().unwrap_or(&handle))),
            name: intern(arg(3).as_str().unwrap_or("Extension")),
            align: if left { Align::Left } else { Align::Right },
            priority: arg(11).as_f64().unwrap_or(0.0),
            text: arg(4).as_str().unwrap_or_default().to_string(),
            tooltip: text(&arg(5)),
            command: arg(7)["id"].is_string().then_some(STATUS_COMMAND),
            kind: match background.as_deref() {
                Some("statusBarItem.errorBackground") => Kind::Error,
                Some("statusBarItem.warningBackground") => Kind::Warning,
                _ => Kind::Standard,
            },
        };
        let command = arg(7)["id"].as_str().map(|id| {
            let given = arg(7)["arguments"].as_array().cloned();
            (id.to_string(), given.unwrap_or_default())
        });
        let item = Item {
            handle,
            entry,
            command,
        };
        match self.status.iter_mut().find(|i| i.handle == item.handle) {
            Some(there) => *there = item,
            None => self.status.push(item),
        }
    }

    /// The status bar's entries.
    pub(crate) fn entries(&self) -> impl Iterator<Item = StatusEntry> {
        // The latest work shows in the one place there is for it.
        let busy = self
            .work
            .values()
            .rev()
            .find(|w| w.place == WINDOW && w.due);
        let busy = busy.map(|w| StatusEntry {
            id: "status.progress",
            name: "Progress Message",
            align: Align::Left,
            priority: -f64::MAX,
            text: format!("$(sync~spin) {}", w.text()),
            tooltip: None,
            command: None,
            kind: Kind::Standard,
        });
        self.status.iter().map(|i| i.entry.clone()).chain(busy)
    }
}

impl Workbench {
    /// Takes a call about the status bar or progress. Whether it was one.
    pub(crate) fn exthost_screen(
        &mut self,
        actor: &str,
        method: &str,
        args: &[Arg],
        cx: &mut Context<Self>,
    ) -> bool {
        let arg = |n: usize| args.get(n).map_or(Value::Null, |a| a.json().clone());
        let Some(on) = self.exthost.on_mut() else {
            return false;
        };
        match (actor, method) {
            ("MainThreadStatusBar", "$setEntry") => on.screen.set(arg),
            ("MainThreadStatusBar", "$disposeEntry") => {
                let handle = arg(0);
                on.screen.status.retain(|i| handle != *i.handle);
            }
            ("MainThreadProgress", "$startProgress") => {
                let (handle, options) = (arg(0).as_i64().unwrap_or(-1), arg(1));
                let from = &options["source"];
                let work = Work {
                    place: options["location"].as_i64().unwrap_or(0),
                    title: text(&options["title"]).unwrap_or_default(),
                    message: String::new(),
                    source: text(&from["label"]).map(|label| Source {
                        id: format!("ext:{}", text(&from["id"]).unwrap_or(label.clone())),
                        label,
                    }),
                    can_stop: options["cancellable"] == true,
                    done: None,
                    due: false,
                    note: None,
                };
                on.screen.work.insert(handle, work);
                let window = self.window;
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(DELAY).await;
                    let due = |wb: &mut Workbench, cx: &mut Context<Workbench>| {
                        wb.exthost_progress_due(handle, cx);
                    };
                    crate::documents::update_workbench_app(&this, window, cx, due).await;
                })
                .detach();
            }
            ("MainThreadProgress", "$progressReport") => {
                let (handle, step) = (arg(0).as_i64().unwrap_or(-1), arg(1));
                let Some(work) = on.screen.work.get_mut(&handle) else {
                    return true;
                };
                if let Some(message) = step["message"].as_str() {
                    work.message = message.to_string();
                }
                if let Some(more) = step["increment"].as_f64() {
                    work.done = Some(work.done.unwrap_or(0.0) + more);
                }
                if let Some(id) = work.note {
                    let (text, progress) = (work.text(), work.progress());
                    self.notif.model.update_message(id, &text);
                    self.notif.model.update_progress(id, progress);
                    self.pump_notifications(cx);
                }
            }
            ("MainThreadProgress", "$progressEnd") => {
                let work = on.screen.work.remove(&arg(0).as_i64().unwrap_or(-1));
                if let Some(id) = work.and_then(|w| w.note) {
                    self.exthost_close_note(id, cx);
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Work that has lasted for the [`DELAY`] is shown from now on.
    fn exthost_progress_due(&mut self, handle: i64, cx: &mut Context<Self>) {
        let work = self.exthost.on_mut().map(|on| &mut on.screen.work);
        let Some(work) = work.and_then(|w| w.get_mut(&handle)) else {
            return;
        };
        work.due = true;
        cx.notify();
        if work.place != NOTIFICATION {
            return;
        }
        let mut spec = crate::notifications::spec_of(Severity::Info, work.text());
        spec.progress = Some(work.progress());
        spec.source = work.source.clone();
        if work.can_stop {
            spec.actions.primary = vec![Action {
                id: "extension.progress.cancel".into(),
                label: "Cancel".into(),
                command: None,
                run: Some(ActionRun::ExtensionProgress { handle }),
            }];
        }
        let note = self.notify(spec, cx);
        let on = self.exthost.on_mut();
        if let Some(work) = on.and_then(|on| on.screen.work.get_mut(&handle)) {
            work.note = note;
        }
    }

    /// The user wants an extension to stop what it is doing; it ends the progress itself.
    pub(crate) fn exthost_progress_stopped(&mut self, handle: i64) {
        if let Some(on) = self.exthost.on() {
            let args = vec![json!(handle)];
            on.tell("ExtHostProgress", "$acceptProgressCanceled", args);
        }
    }

    pub(crate) fn exthost_close_note(&mut self, id: NotificationId, cx: &mut Context<Self>) {
        self.notif.model.close(id);
        self.pump_notifications(cx);
    }

    /// Takes what a stopped host had on screen away.
    pub(crate) fn exthost_clear_screen(&mut self, screen: Screen, cx: &mut Context<Self>) {
        for id in screen.work.into_values().filter_map(|w| w.note) {
            self.exthost_close_note(id, cx);
        }
    }

    /// An extension's status bar item was clicked.
    pub(crate) fn exthost_status_clicked(
        &mut self,
        id: &str,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.exthost.on().map(|on| &on.screen.status);
        let item = items.and_then(|all| all.iter().find(|i| i.entry.id == id));
        if let Some((command, given)) = item.and_then(|i| i.command.clone()) {
            self.exthost_any_command(&command, given, window, cx);
        }
    }

    /// Runs a command an extension has put on a control: its own, another extension's, or one
    /// of the app's.
    pub(crate) fn exthost_any_command(
        &mut self,
        id: &str,
        given: Vec<Value>,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let known = self.exthost.on().is_some_and(|on| on.commands.contains(id));
        if !known && self.app_command(id, cx) {
            self.run_command(id, window, cx);
        } else {
            self.exthost_run(id, given, cx);
        }
    }

    /// Whether `id` is a command of the app itself.
    fn app_command(&self, id: &str, cx: &App) -> bool {
        let all = cx.try_global::<crate::extensions::Extensions>();
        crate::commands::exists(id, cx) && !all.is_some_and(|a| a.commands.needs_host(id))
    }
}
