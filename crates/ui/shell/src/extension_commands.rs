//! The commands extensions bring: listed in the Command Palette and found by id everywhere, like
//! the app's own, before any of the extension's code runs. Running one starts that code.
use crate::{
    extension_points::Points,
    extensions::Extensions,
    globals::{AppHandler, Commands, KeymapGlobal},
    workbench::Workbench,
};
use gpui::{App, BorrowAppContext, Context, Window};
use nv_command::{CommandId, CommandMeta};
use nv_extensions::Installed;
use nv_exthost::Arg;
use nv_keymap::{ContextKeys, WhenExpr};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Mutex,
};

/// `text` for the rest of the run. Only names from installed extensions come here, each once.
pub(crate) fn intern(text: &str) -> &'static str {
    static ALL: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
    let mut all = ALL.lock().unwrap_or_else(|e| e.into_inner());
    let all = all.get_or_insert_default();
    if let Some(there) = all.get(text) {
        return there;
    }
    let new: &'static str = Box::leak(text.to_string().into_boxed_str());
    all.insert(new);
    new
}

/// When the palette lists a command.
#[derive(Default)]
struct Shown(Vec<WhenExpr>);

impl Shown {
    fn never() -> Shown {
        Shown(WhenExpr::parse("false").into_iter().collect())
    }
}

/// The commands of the extensions that are switched on.
#[derive(Default)]
pub(crate) struct ExtensionCommands(
    HashMap<&'static str, Shown>,
    /// Those of them the app runs itself: they show views.
    HashSet<&'static str>,
);

impl ExtensionCommands {
    pub(crate) fn has(&self, id: &str) -> bool {
        self.0.contains_key(id)
    }

    /// Whether an extension has to run for `id`.
    pub(crate) fn needs_host(&self, id: &str) -> bool {
        self.has(id) && !self.1.contains(id)
    }

    /// Whether `id` is an extension's command the palette lists in `ctx`; `None` for others.
    pub(crate) fn lists(&self, id: &str, ctx: &ContextKeys) -> Option<bool> {
        Some(self.0.get(id)?.0.iter().all(|w| w.eval(ctx)))
    }
}

/// What `manifest` says of its commands: id, category, title, and when the palette lists it.
fn commands_of(manifest: &Value) -> Vec<(String, Option<String>, String, Shown)> {
    let contributes = &manifest["contributes"];
    let list = |v: &Value| match v {
        Value::Array(all) => all.clone(),
        Value::Object(_) => vec![v.clone()],
        _ => Vec::new(),
    };
    // A text of the manifest is a string, or its original with the translation.
    let text = |v: &Value| v.as_str().or_else(|| v["value"].as_str()).map(String::from);
    let hides = list(&contributes["menus"]["commandPalette"]);
    let of = |c: &Value| {
        let id = c["command"].as_str().filter(|s| !s.trim().is_empty())?;
        let same = hides.iter().filter(|m| m["command"] == id);
        let whens = same.filter_map(|m| m["when"].as_str());
        let whens = whens.chain(c["enablement"].as_str());
        // A clause that cannot be read does not hide anything.
        let shown = Shown(whens.filter_map(|w| WhenExpr::parse(w).ok()).collect());
        Some((
            id.to_string(),
            text(&c["category"]),
            text(&c["title"])?,
            shown,
        ))
    };
    let commands = list(&contributes["commands"]);
    // A key may run a command that is nowhere else: the palette does not have it.
    let keys = list(&contributes["keybindings"]);
    let keys = keys.iter().filter_map(|k| k["command"].as_str());
    let named = |id: &str| commands.iter().any(|c| c["command"] == id);
    let hidden = keys.filter(|id| !id.starts_with('-') && !named(id));
    let hidden = hidden.map(|id| (id.to_string(), None, id.to_string(), Shown::never()));
    commands.iter().filter_map(of).chain(hidden).collect()
}

/// Makes the app's commands those of `installed`, besides its own.
pub(crate) fn sync(installed: &[Installed], cx: &mut App) {
    if !cx.has_global::<Commands>() {
        return;
    }
    let old = cx.update_global::<Extensions, _>(|all, _| std::mem::take(&mut all.commands));
    let mut new = ExtensionCommands::default();
    cx.update_global::<Commands, _>(|commands, _| {
        for id in old.0.keys() {
            commands.0.unregister(id);
        }
        for e in installed.iter().filter(|e| e.enabled) {
            for (id, category, title, shown) in commands_of(&e.manifest.json) {
                let id = intern(&id);
                let meta = CommandMeta {
                    id: CommandId(id),
                    title: intern(&title),
                    category: category.as_deref().map(intern),
                };
                let run: AppHandler = Rc::new(move |args, _, cx| {
                    let given = Some(args.0.clone()).filter(|a| !a.is_null());
                    Workbench::update_active(cx, move |wb, _, cx| {
                        wb.exthost_run(id, given.into_iter().collect(), cx);
                    });
                });
                // The app's own command of that name stays what it is.
                if commands.0.register(meta, run).is_ok() {
                    new.0.insert(id, shown);
                }
            }
        }
    });
    let points = Points::of(installed);
    cx.update_global::<Commands, _>(|commands, _| {
        for (id, title, shown, run) in view_commands(&points) {
            let meta = CommandMeta {
                id: CommandId(intern(&id)),
                title: intern(&title),
                category: Some("View"),
            };
            if commands.0.register(meta, run).is_ok() {
                new.0.insert(intern(&id), shown);
                new.1.insert(intern(&id));
            }
        }
    });
    let changed = !old.0.is_empty() || !new.0.is_empty();
    let was = cx.update_global::<Extensions, _>(|all, _| {
        all.commands = new;
        std::mem::replace(&mut all.points, points)
    });
    crate::extension_data::changed(was, cx);
    if changed {
        bind(installed, cx);
    }
}

/// What shows the containers and views of extensions.
fn view_commands(points: &Points) -> Vec<(String, String, Shown, AppHandler)> {
    type Run = fn(&mut Workbench, &'static str, &mut Window, &mut Context<Workbench>);
    let run = |id: &'static str, run: Run| -> AppHandler {
        Rc::new(move |_, _, cx| {
            Workbench::update_active(cx, move |wb, window, cx| run(wb, id, window, cx))
        })
    };
    let mut all = Vec::new();
    for c in &points.containers {
        all.push((
            format!("workbench.view.extension.{}", c.id),
            format!("Show {}", c.title),
            Shown::default(),
            run(c.id, Workbench::open_extension_container),
        ));
        if c.in_panel {
            let toggle: Run = |wb, id, window, cx| wb.toggle_extension_panel(id, window, cx);
            let (id, title) = (c.id.to_string(), c.title.to_string());
            all.push((id, title, Shown::never(), run(c.id, toggle)));
        }
    }
    // A view in a container of the app is not shown.
    let views = points.all_views().iter();
    for v in views.filter(|v| points.container(v.container).is_some()) {
        all.push((
            format!("{}.focus", v.id),
            format!("Focus on {} View", v.name),
            Shown::default(),
            run(v.id, Workbench::focus_extension_view),
        ));
    }
    all
}

/// The key bindings of `manifest`, as `keybindings.json` has them, for this system.
fn keys_of(manifest: &Value) -> Vec<Value> {
    let own = if cfg!(target_os = "macos") {
        "mac"
    } else {
        "linux"
    };
    let all = &manifest["contributes"]["keybindings"];
    let one = all.is_object().then_some(all);
    let all = all.as_array().into_iter().flatten().chain(one);
    all.filter_map(|b| {
        let key = b[own].as_str().or_else(|| b["key"].as_str())?;
        let command = b["command"].as_str().filter(|c| !c.starts_with('-'))?;
        let mut binding = json!({"key": key, "command": command});
        for more in ["when", "args"] {
            if let Some(value) = b.get(more) {
                binding[more] = value.clone();
            }
        }
        Some(binding)
    })
    .collect()
}

/// Gives the commands of `installed` their keys. The user's are read again: they may be for
/// commands that were not there before.
fn bind(installed: &[Installed], cx: &mut App) {
    if !cx.has_global::<KeymapGlobal>() {
        return;
    }
    let on = installed.iter().filter(|e| e.enabled);
    let keys: Vec<Value> = on.flat_map(|e| keys_of(&e.manifest.json)).collect();
    let registered: HashSet<&'static str> = {
        let all = cx.global::<Commands>().0.iter();
        all.map(|e| e.meta.id.0).collect()
    };
    let keys = Value::from(keys).to_string();
    let keymap = &mut cx.global_mut::<KeymapGlobal>().keymap;
    keymap.set_extension_layer(&keys, &|id| registered.contains(id));
    match crate::user::keybindings_file(cx) {
        Some(file) => {
            crate::load_user_keybindings(cx, &file);
        }
        None => {
            crate::watermark::bump_keymap_revision(cx);
            cx.defer(crate::menus::refresh);
        }
    }
}

impl Workbench {
    /// Runs command `id` of an extension, whose code may have to be started first.
    pub(crate) fn exthost_run(&mut self, id: &str, given: Vec<Value>, cx: &mut Context<Self>) {
        // A command works on what is selected now.
        self.exthost_editors(cx);
        let Some(on) = self.exthost.on() else {
            if !self.exthost_start_for(id, given, cx) {
                let text = if self.is_workspace_trusted() {
                    format!("'{id}' cannot run: its extension is not running.")
                } else {
                    "This extension does not run in Restricted Mode. Trust the folder to use it."
                        .to_string()
                };
                self.notify_error(text, cx);
            }
            return;
        };
        let args = vec![json!(format!("onCommand:{id}")), json!(0)];
        let args = args.into_iter().map(Arg::Json).collect();
        let started = on
            .host
            .call("ExtHostExtensionService", "$activateByEvent", args);
        let (id, window) = (id.to_string(), self.window);
        cx.spawn(async move |this, cx| {
            // An extension that fails to start says so itself; the command then fails too.
            let _ = started.await;
            let call = move |wb: &mut Workbench, cx: &mut Context<Workbench>| {
                wb.exthost_command(&id, given, None, cx);
            };
            crate::documents::update_workbench_app(&this, window, cx, call).await;
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_read_with_when_they_are_listed() {
        let m = json!({"contributes": {
            "commands": [
                {"command": "one", "title": "One", "category": "A", "enablement": "ready"},
                {"command": "two", "title": {"value": "Zwei", "original": "Two"}},
                {"command": "odd", "title": "Odd"},
                {"command": " ", "title": "No id"}, {"command": "untitled"},
            ],
            "menus": {"commandPalette": [
                {"command": "two", "when": "false"}, {"command": "odd", "when": "&& ("},
                {"command": "one", "when": "open"},
            ]},
        }});
        let all = commands_of(&m);
        let names: Vec<(&str, &str)> = all.iter().map(|c| (&*c.0, &*c.2)).collect();
        assert_eq!(names, [("one", "One"), ("two", "Zwei"), ("odd", "Odd")]);
        assert_eq!(all[0].1.as_deref(), Some("A"));
        let mut ctx = ContextKeys::new();
        let shown = |ctx: &ContextKeys| -> Vec<bool> {
            all.iter()
                .map(|c| c.3.0.iter().all(|w| w.eval(ctx)))
                .collect()
        };
        assert_eq!(shown(&ctx), [false, false, true]);
        ctx.set_bool("ready", true);
        assert_eq!(shown(&ctx), [false, false, true], "both clauses count");
        ctx.set_bool("open", true);
        assert_eq!(shown(&ctx), [true, false, true]);
    }

    #[test]
    fn a_name_is_kept_once() {
        let a = intern("some command");
        assert!(std::ptr::eq(a, intern(&String::from("some command"))));
    }
}
