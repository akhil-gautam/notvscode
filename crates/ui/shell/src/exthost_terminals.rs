//! Terminals and tasks of extensions. A terminal an extension makes is one of the panel's; a
//! task is a command line in a terminal of its own, which stays with its output when the
//! command is over. Extensions hear of every terminal and of every task they can see.
use crate::{
    panel::PanelView,
    terminal_panel::{INITIAL_SIZE, Own},
    workbench::Workbench,
};
use futures::StreamExt;
use gpui::{Context, Window};
use nv_exthost::{Arg, Reply, Responder, dto};
use nv_terminal::{Launch, Played, Terminal, TerminalOptions};
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// `TerminalExitReason`.
const BY_ITSELF: u8 = 2;
const BY_THE_USER: u8 = 3;
const BY_AN_EXTENSION: u8 = 4;

#[derive(Default)]
pub(crate) struct Terminals {
    /// The terminals extensions made, by the name the host gave them.
    names: HashMap<String, u32>,
    /// What the host knows: the terminals with their titles, and the active one.
    told: Vec<(u32, String)>,
    active: Option<u32>,
    /// Whose process id the host has.
    pids: HashSet<u32>,
    /// How a terminal that is gone ended.
    ends: HashMap<u32, (Option<i32>, u8)>,
    /// Terminals whose program an extension plays.
    played: HashSet<u32>,
    /// Who provides tasks of a type.
    providers: Vec<(i64, String)>,
    /// The tasks seen so far (`ITaskDTO`).
    tasks: HashMap<String, Value>,
    /// The tasks that run, and where.
    running: Vec<(String, u32)>,
}

/// The number extensions know a terminal by.
fn number(id: u32) -> Value {
    json!(u64::from(id) + 1)
}

fn note(message: &str) -> String {
    format!("\x1b[0m\x1b[7m * \x1b[0m {message} \r\n")
}

fn error(why: &str) -> Reply {
    Reply::Error(Some(json!({
        "$isError": true, "name": "Error", "message": why, "stack": "",
    })))
}

fn env_of(env: &Value) -> Vec<(String, Option<String>)> {
    let all = env.as_object().into_iter().flatten();
    all.map(|(name, value)| (name.clone(), value.as_str().map(str::to_string)))
        .collect()
}

fn folder_of(cwd: &Value) -> Option<std::path::PathBuf> {
    let text = cwd.as_str().filter(|c| !c.is_empty());
    text.map(Into::into).or_else(|| dto::file_of(cwd))
}

fn words(list: &Value) -> Vec<String> {
    match list {
        Value::String(one) => vec![one.clone()],
        Value::Array(all) => all
            .iter()
            .filter_map(|a| a.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

/// A part of a shell's command line: a text, or one that says how it is to be quoted.
fn quoted(part: &Value, command: bool) -> String {
    let strong = |text: &str| format!("'{}'", text.replace('\'', r"'\''"));
    if let Some(text) = part.as_str() {
        let quoted = ['\'', '"']
            .iter()
            .any(|q| text.len() > 1 && text.starts_with(*q) && text.ends_with(*q));
        // A command may be a whole line already.
        return if command || quoted || !text.contains(char::is_whitespace) {
            text.to_string()
        } else {
            strong(text)
        };
    }
    let text = part["value"].as_str().unwrap_or_default();
    match part["quoting"].as_i64() {
        // `ShellQuoting.Escape`
        Some(1) => {
            let mut out = String::new();
            for c in text.chars() {
                if matches!(c, ' ' | '"' | '\'' | '\\') {
                    out.push('\\');
                }
                out.push(c);
            }
            out
        }
        // `ShellQuoting.Weak`: the shell still replaces variables.
        Some(3) => format!("\"{}\"", text.replace('"', "\\\"")),
        _ => strong(text),
    }
}

/// What a task runs (`IShellExecutionDTO` or `IProcessExecutionDTO`), and its line to read.
fn execution(task: &Value) -> Option<(Own, String)> {
    let run = &task["execution"];
    let options = &run["options"];
    let mut own = Own {
        cwd: folder_of(&options["cwd"]),
        env: env_of(&options["env"]),
        task: true,
        ..Own::default()
    };
    if let Some(process) = run["process"].as_str() {
        let args = words(&run["args"]);
        let line = [vec![process.to_string()], args.clone()].concat().join(" ");
        own.program = Some((process.to_string(), args));
        return Some((own, line));
    }
    let line = match run["commandLine"].as_str() {
        Some(line) => line.to_string(),
        None if run["command"].is_null() => return None,
        None => {
            let args = run["args"].as_array().into_iter().flatten();
            let all = args.map(|a| quoted(a, false));
            let parts: Vec<_> = std::iter::once(quoted(&run["command"], true))
                .chain(all)
                .collect();
            parts.join(" ")
        }
    };
    if let Some(shell) = options["executable"].as_str() {
        own.program = Some((shell.to_string(), words(&options["shellArgs"])));
    }
    own.command = Some(line.clone());
    Some((own, line))
}

/// The id of a task: the same for the same task.
fn id_of(task: &Value) -> String {
    if let Some(id) = task["_id"].as_str().or(task["id"].as_str()) {
        return id.to_string();
    }
    let part = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let who = part(&task["source"]["extensionId"]);
    format!("{who}.{}.{}", part(&task["name"]), task["definition"])
}

impl Workbench {
    fn exthost_terminal_id(&self, id: &Value) -> Option<u32> {
        let id = match id.as_str() {
            Some(name) => *self.exthost.on()?.terminals.names.get(name)?,
            None => u32::try_from(id.as_u64()?.checked_sub(1)?).ok()?,
        };
        self.terminals.get(id).map(|_| id)
    }

    /// Takes a call about terminals or tasks; gives back `to` when it is neither.
    pub(crate) fn exthost_terminal(
        &mut self,
        actor: &str,
        method: &str,
        args: &[Arg],
        to: Responder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Responder> {
        let arg = |n: usize| args.get(n).map_or(&Value::Null, Arg::json);
        match actor {
            "MainThreadTask" => {
                self.exthost_task(method, arg(0), arg(1), to, window, cx);
                return None;
            }
            "MainThreadTerminalService" => {}
            _ => return Some(to),
        }
        let id = self.exthost_terminal_id(arg(0));
        match (method, id) {
            ("$createTerminal", _) => {
                let name = arg(0).as_str().unwrap_or_default().to_string();
                self.exthost_create_terminal(name, arg(1).clone(), to, window, cx);
            }
            ("$sendText", Some(id)) => {
                let text = arg(1).as_str().unwrap_or_default();
                let mut text = text.replace("\r\n", "\r").replace('\n', "\r");
                if arg(2) == true && !text.ends_with('\r') {
                    text.push('\r');
                }
                if let Some(t) = self.terminals.get(id) {
                    let write = |t: &mut Terminal| t.write(text.into_bytes());
                    t.view
                        .clone()
                        .update(cx, |v, cx| v.update_terminal(cx, write));
                }
            }
            ("$show", Some(id)) => self.show_terminal(id, arg(1) != true, window, cx),
            ("$hide", Some(id)) => {
                let front = self.terminals.active().is_some_and(|t| t.id == id);
                if front && self.panel_visible && self.panel_view == PanelView::Terminal {
                    self.panel_visible = false;
                    self.focus_active_editor(window, cx);
                    cx.notify();
                }
            }
            ("$dispose", Some(id)) => {
                if let Some(on) = self.exthost.on_mut() {
                    on.terminals.ends.insert(id, (None, BY_AN_EXTENSION));
                }
                self.kill_terminal(id, window, cx);
            }
            ("$sendProcessData", Some(id)) => {
                let data = arg(1).as_str().unwrap_or_default().to_string();
                self.played(id, cx, |t| t.feed(data.as_bytes()));
            }
            ("$sendProcessProperty", Some(id)) => {
                if let Some(title) = arg(1)["value"]
                    .as_str()
                    .filter(|_| arg(1)["type"] == "title")
                    && let Some(t) = self.terminals.get_mut(id)
                {
                    t.title_override = Some(title.to_string());
                    cx.notify();
                }
            }
            ("$sendProcessExit", Some(id)) => {
                let code = arg(1).as_i64().map_or(0, |c| c as i32);
                self.played(id, cx, |t| t.simulate_exit(Some(code)));
            }
            ("$dispose" | "$hide" | "$show" | "$sendText", None) => {}
            _ => return Some(to),
        }
        None
    }

    /// Changes a terminal whose program an extension plays; no other.
    fn played(&mut self, id: u32, cx: &mut Context<Self>, f: impl FnOnce(&mut Terminal)) {
        let on = self.exthost.on();
        if on.is_some_and(|on| on.terminals.played.contains(&id))
            && let Some(t) = self.terminals.get(id)
        {
            t.view.clone().update(cx, |v, cx| v.update_terminal(cx, f));
        }
    }

    fn show_terminal(&mut self, id: u32, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        if focus {
            return self.focus_terminal_instance(id, window, cx);
        }
        self.terminals.set_active(id);
        self.panel_visible = true;
        self.panel_view = PanelView::Terminal;
        cx.notify();
    }

    fn exthost_create_terminal(
        &mut self,
        name: String,
        config: Value,
        to: Responder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.terminal_allowed() {
            let run = self.exthost.run();
            let trust = self.ensure_terminal_trust(window, cx);
            cx.spawn_in(window, async move |this, cx| {
                let granted = trust.await;
                crate::documents::update_workbench(&this, cx, move |wb, window, cx| {
                    if granted && wb.terminal_allowed() && wb.exthost.run() == run {
                        wb.exthost_create_terminal(name, config, to, window, cx);
                    } else {
                        to.reply(error(crate::trust::strings::TERMINAL_DENIED));
                    }
                })
                .await;
            })
            .detach();
            return;
        }
        let title = config["name"].as_str().map(str::to_string);
        let parent = &config["location"]["parentTerminal"];
        let split = match self.exthost_terminal_id(parent) {
            Some(parent) => {
                self.terminals.set_active(parent);
                true
            }
            None => config["location"]["splitActiveTerminal"] == true,
        } && !self.terminals.is_empty();
        if config["isExtensionCustomPtyTerminal"] == true {
            let id = self.exthost_play(title, split, window, cx);
            if let Some(on) = self.exthost.on_mut() {
                on.terminals.names.insert(name, id);
            }
            self.exthost_tell_terminals(cx);
            self.exthost_start_play(id);
            return to.reply(Reply::Empty);
        }
        let text = &config["initialText"];
        let text = text.as_str().or(text["text"].as_str());
        let own = Own {
            name: title,
            program: config["shellPath"]
                .as_str()
                .map(|p| (p.to_string(), words(&config["shellArgs"]))),
            cwd: folder_of(&config["cwd"]),
            env: env_of(&config["env"]),
            banner: text.map_or(String::new(), |t| {
                format!("{}\r\n", t.replace("\r\n", "\n").replace('\n', "\r\n"))
            }),
            ..Own::default()
        };
        match self.start_terminal(Some(Arc::new(own)), split, false, window, cx) {
            Ok(id) => {
                if let Some(on) = self.exthost.on_mut() {
                    on.terminals.names.insert(name, id);
                }
                self.exthost_tell_terminals(cx);
                to.reply(Reply::Empty);
            }
            Err(why) => to.reply(error(&why)),
        }
    }

    /// A terminal whose program an extension plays (`Pseudoterminal`).
    fn exthost_play(
        &mut self,
        title: Option<String>,
        split: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> u32 {
        let options = TerminalOptions::from_settings(&self.settings.settings().terminal);
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        let terminal = Terminal::new_played(INITIAL_SIZE, options, tx);
        let launch = Launch::default();
        let id = self.add_terminal(terminal, launch, None, split, false, window, cx);
        if let Some(t) = self.terminals.get_mut(id) {
            t.title_override = title;
        }
        let Some(on) = self.exthost.on_mut() else {
            return id;
        };
        on.terminals.played.insert(id);
        let host = on.host.clone();
        cx.background_executor()
            .spawn(async move {
                // It ends with the terminal, which has the other end.
                while let Some(event) = rx.next().await {
                    let (method, args) = match event {
                        Played::Input(bytes) => {
                            let text = String::from_utf8_lossy(&bytes).into_owned();
                            ("$acceptProcessInput", vec![number(id), json!(text)])
                        }
                        Played::Size(size) => {
                            let size = [json!(size.cols), json!(size.rows)];
                            let args = [vec![number(id)], size.to_vec()].concat();
                            ("$acceptProcessResize", args)
                        }
                    };
                    let args = args.into_iter().map(Arg::Json).collect();
                    drop(host.call("ExtHostTerminalService", method, args));
                }
            })
            .detach();
        id
    }

    /// The host knows the terminal: what plays its program begins.
    fn exthost_start_play(&self, id: u32) {
        if let Some(on) = self.exthost.on() {
            let size = json!({"columns": INITIAL_SIZE.cols, "rows": INITIAL_SIZE.rows});
            let args = vec![number(id), size];
            on.tell("ExtHostTerminalService", "$startExtensionTerminal", args);
        }
    }

    /// Tells the host which terminals there are and which one is active.
    pub(crate) fn exthost_tell_terminals(&mut self, cx: &mut Context<Self>) {
        if self.exthost.on().is_none() {
            return;
        }
        let now: Vec<(u32, String, Option<u32>)> = self
            .terminals
            .all()
            .map(|t| (t.id, t.title(cx), t.view.read(cx).terminal().pid()))
            .collect();
        let active = self.terminals.active().map(|t| t.id);
        let Some(on) = self.exthost.on_mut() else {
            return;
        };
        let same = now.len() == on.terminals.told.len()
            && now
                .iter()
                .zip(&on.terminals.told)
                .all(|(a, b)| a.0 == b.0 && a.1 == b.1);
        let pid = |t: &(u32, String, Option<u32>)| {
            t.2.filter(|_| !on.terminals.pids.contains(&t.0))
                .map(|pid| (t.0, pid))
        };
        let pids: Vec<(u32, u32)> = now.iter().filter_map(pid).collect();
        if same && active == on.terminals.active && pids.is_empty() {
            return;
        }
        let who = "ExtHostTerminalService";
        let told = std::mem::take(&mut on.terminals.told);
        let mut ended = Vec::new();
        for (id, _) in &told {
            if now.iter().any(|t| t.0 == *id) {
                continue;
            }
            let (code, why) = (on.terminals.ends.remove(id)).unwrap_or((None, BY_THE_USER));
            if on.terminals.played.remove(id) {
                on.tell(
                    who,
                    "$acceptProcessShutdown",
                    vec![number(*id), json!(false)],
                );
            }
            on.terminals.names.retain(|_, n| n != id);
            on.terminals.pids.remove(id);
            let args = vec![number(*id), json!(code), json!(why)];
            on.tell(who, "$acceptTerminalClosed", args);
            ended.push(*id);
        }
        for (id, title, _) in &now {
            match told.iter().find(|t| t.0 == *id) {
                None => {
                    let mut names = on.terminals.names.iter();
                    let name = names.find(|(_, n)| *n == id).map(|(name, _)| name);
                    let args = vec![
                        number(*id),
                        json!(name),
                        json!(title),
                        json!({"name": title}),
                    ];
                    on.tell(who, "$acceptTerminalOpened", args);
                }
                Some((_, was)) if was != title => {
                    let args = vec![number(*id), json!(title)];
                    on.tell(who, "$acceptTerminalTitleChange", args);
                }
                Some(_) => {}
            }
        }
        for (id, pid) in pids {
            on.terminals.pids.insert(id);
            let args = vec![number(id), json!(pid)];
            on.tell(who, "$acceptTerminalProcessId", args);
        }
        if active != on.terminals.active {
            on.terminals.active = active;
            let args = vec![active.map_or(Value::Null, number)];
            on.tell(who, "$acceptActiveTerminalChanged", args);
        }
        on.terminals.told = now.into_iter().map(|(id, title, _)| (id, title)).collect();
        for id in ended {
            self.exthost_task_ended(id, None);
        }
    }

    /// A terminal's program is over. Whether the terminal stays: a task's does, with what it
    /// wrote, until a key is pressed.
    pub(crate) fn exthost_terminal_exited(
        &mut self,
        id: u32,
        code: Option<i32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(on) = self.exthost.on_mut() {
            on.terminals.ends.insert(id, (code, BY_ITSELF));
        }
        let Some(t) = self.terminals.get_mut(id) else {
            return false;
        };
        let Some(own) = t.own.clone().filter(|o| o.task) else {
            return false;
        };
        if std::mem::replace(&mut t.over, true) {
            // The key after the end.
            self.kill_terminal(id, window, cx);
            return true;
        }
        let failed = code != Some(0);
        let mut message = String::from("\r\n");
        if let Some(code) = code.filter(|c| *c != 0) {
            let line = t.launch.command_line();
            let why = match own.command.is_some() || own.program.is_some() {
                true => {
                    format!("The terminal process \"{line}\" terminated with exit code: {code}.")
                }
                false => format!("The terminal process terminated with exit code: {code}."),
            };
            message.push_str(&note(&why));
        }
        message.push_str(&note(
            "Terminal will be reused by tasks, press any key to close it.",
        ));
        let view = t.view.clone();
        view.update(cx, |v, cx| v.update_terminal(cx, |t| t.hold(&message)));
        self.exthost_task_ended(id, code);
        // One that was to stay quiet has something to say now.
        if failed && !self.panel_visible {
            self.show_terminal(id, false, window, cx);
        }
        true
    }

    /// Terminals an extension plays end with the extension's host.
    pub(crate) fn exthost_drop_terminals(&mut self, of: Terminals, cx: &mut Context<Self>) {
        for id in of.played {
            if let Some(t) = self.terminals.get(id) {
                let end = |t: &mut Terminal| t.simulate_exit(None);
                t.view
                    .clone()
                    .update(cx, |v, cx| v.update_terminal(cx, end));
            }
        }
    }

    fn exthost_task(
        &mut self,
        method: &str,
        value: &Value,
        more: &Value,
        to: Responder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(on) = self.exthost.on_mut() else {
            return;
        };
        let of = &mut on.terminals;
        match method {
            "$registerTaskProvider" => {
                if let (Some(handle), Some(kind)) = (value.as_i64(), more.as_str()) {
                    of.providers.push((handle, kind.to_string()));
                }
                to.reply(Reply::Empty);
            }
            "$unregisterTaskProvider" => {
                of.providers.retain(|(h, _)| *value != *h);
                to.reply(Reply::Empty);
            }
            "$createTaskId" => to.reply(Reply::Json(json!(id_of(value)))),
            "$getTaskExecution" => match self.exthost_task_of(value) {
                Some((id, task)) => to.reply(Reply::Json(json!({"id": id, "task": task}))),
                None => to.reply(error("Task not found")),
            },
            "$fetchTasks" => self.exthost_fetch_tasks(value["type"].as_str(), to, cx),
            "$executeTask" => {
                let Some((id, task)) = self.exthost_task_of(value) else {
                    return to.reply(error("Task not found"));
                };
                match self.exthost_run_task(&id, &task, window, cx) {
                    Ok(()) => to.reply(Reply::Json(json!({"id": id, "task": task}))),
                    Err(why) => to.reply(error(&why)),
                }
            }
            "$terminateTask" => {
                let id = value.as_str().unwrap_or_default();
                let run = of.running.iter().find(|(t, _)| t == id).map(|r| r.1);
                if let Some(terminal) = run {
                    of.ends.insert(terminal, (None, BY_AN_EXTENSION));
                    self.kill_terminal(terminal, window, cx);
                    self.exthost_tell_terminals(cx);
                }
                to.reply(Reply::Empty);
            }
            "$customExecutionComplete" => {
                let id = value.as_str().unwrap_or_default();
                let run = of.running.iter().find(|(t, _)| t == id).map(|r| r.1);
                if let Some(terminal) = run {
                    let code = more.as_i64().map_or(0, |c| c as i32);
                    self.played(terminal, cx, |t| t.simulate_exit(Some(code)));
                }
                to.reply(Reply::Empty);
            }
            // `$registerTaskSystem`, `$registerSupportedExecutions`: nothing to do here.
            _ => to.reply(Reply::Empty),
        }
    }

    /// The task a call means: a whole one, or one seen before.
    fn exthost_task_of(&mut self, value: &Value) -> Option<(String, Value)> {
        let id = id_of(value);
        let seen = &mut self.exthost.on_mut()?.terminals.tasks;
        if value["definition"].is_object() {
            let mut task = value.clone();
            task["_id"] = json!(id);
            seen.insert(id.clone(), task);
        }
        let task = seen.get(&id)?.clone();
        Some((id, task))
    }

    /// The tasks extensions offer.
    fn exthost_fetch_tasks(&mut self, kind: Option<&str>, to: Responder, cx: &mut Context<Self>) {
        let Some(on) = self.exthost.on() else {
            return;
        };
        let all = &on.terminals.providers;
        let types: Map<String, Value> = all.iter().map(|(_, t)| (t.clone(), json!(true))).collect();
        let asked: Vec<_> = all
            .iter()
            .filter(|(_, t)| kind.is_none_or(|k| k == t))
            .map(|(handle, _)| {
                let args = vec![Arg::Json(json!(handle)), Arg::Json(json!(types))];
                on.host.call("ExtHostTask", "$provideTasks", args)
            })
            .collect();
        let (run, window) = (self.exthost.run(), self.window);
        cx.spawn(async move |this, cx| {
            let mut tasks = Vec::new();
            for reply in futures::future::join_all(asked).await {
                if let Ok(Reply::Json(mut set)) = reply
                    && let Value::Array(all) = set["tasks"].take()
                {
                    tasks.extend(all);
                }
            }
            let done = move |wb: &mut Workbench, _: &mut Context<Workbench>| {
                if wb.exthost.run() == run {
                    let all: Vec<Value> = tasks
                        .iter()
                        .filter_map(|t| wb.exthost_task_of(t))
                        .map(|(_, task)| task)
                        .collect();
                    to.reply(Reply::Json(json!(all)));
                }
            };
            crate::documents::update_workbench_app(&this, window, cx, done).await;
        })
        .detach();
    }

    fn exthost_run_task(
        &mut self,
        id: &str,
        task: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.terminal_allowed() {
            return Err(crate::trust::strings::TERMINAL_DENIED.to_string());
        }
        let name = task["name"].as_str().unwrap_or_default();
        let running = self.exthost.on().map(|on| &on.terminals.running);
        if let Some((_, terminal)) = running.and_then(|r| r.iter().find(|r| r.0 == id)) {
            let terminal = *terminal;
            self.show_terminal(terminal, false, window, cx);
            return Err(format!("The task '{name}' is already active."));
        }
        // `TaskRevealKind`: 1 always, 2 when something is wrong, 3 never.
        let look = &task["presentationOptions"];
        let show = look["reveal"].as_i64().unwrap_or(1) == 1;
        let focus = look["focus"] == true;
        // The terminal of a task that is over makes room: its own first.
        let free = |t: &&crate::terminal_panel::TerminalInstance| t.over;
        let own = |t: &&crate::terminal_panel::TerminalInstance| {
            t.over && t.title_override.as_deref() == Some(name)
        };
        let old = self.terminals.all().find(own);
        let old = old
            .or_else(|| self.terminals.all().find(free))
            .map(|t| t.id);

        let custom = task["execution"]["customExecution"].is_string();
        let terminal = if custom {
            let terminal = self.exthost_play(Some(name.to_string()), false, window, cx);
            let own = Own {
                task: true,
                ..Own::default()
            };
            if let Some(t) = self.terminals.get_mut(terminal) {
                t.own = Some(Arc::new(own));
            }
            terminal
        } else {
            let (mut own, line) =
                execution(task).ok_or_else(|| format!("The task '{name}' has nothing to run."))?;
            own.name = Some(name.to_string());
            if look["echo"] != false {
                let what = match self.folder.as_deref() {
                    Some(folder) => format!(
                        "Executing task in folder {}: {line}",
                        crate::folder::folder_name(folder)
                    ),
                    None => format!("Executing task: {line}"),
                };
                own.banner = format!("{}\r\n", note(&what.replace('\n', "\r\n")));
            }
            self.start_terminal(Some(Arc::new(own)), false, false, window, cx)?
        };
        if let Some(old) = old {
            self.kill_terminal(old, window, cx);
        }
        self.exthost_tell_terminals(cx);
        if let Some(on) = self.exthost.on_mut() {
            on.terminals.running.push((id.to_string(), terminal));
            let run = json!({"id": id, "task": task});
            let args = vec![run, number(terminal), task["definition"].clone()];
            on.tell("ExtHostTask", "$onDidStartTask", args);
            if !custom {
                let pid = self.terminals.get(terminal);
                let pid = pid.and_then(|t| t.view.read(cx).terminal().pid());
                let args = vec![json!({"id": id, "processId": pid.unwrap_or(0)})];
                on.tell("ExtHostTask", "$onDidStartTaskProcess", args);
            }
        }
        if custom {
            self.exthost_start_play(terminal);
        }
        if show || focus {
            self.show_terminal(terminal, focus, window, cx);
        }
        Ok(())
    }

    /// The task in terminal `id` is over, if there is one.
    fn exthost_task_ended(&mut self, id: u32, code: Option<i32>) {
        let Some(on) = self.exthost.on_mut() else {
            return;
        };
        let running = &mut on.terminals.running;
        let Some(at) = running.iter().position(|r| r.1 == id) else {
            return;
        };
        let (task, _) = running.remove(at);
        let args = vec![json!({"id": task, "exitCode": code})];
        on.tell("ExtHostTask", "$onDidEndTaskProcess", args);
        let run = json!({"id": task, "task": on.terminals.tasks.get(&task)});
        on.tell("ExtHostTask", "$OnDidEndTask", vec![run]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_task_says_what_it_runs() {
        let task = |run: Value| json!({"name": "build", "execution": run});
        let line = |run: Value| execution(&task(run)).map(|(_, line)| line);
        let whole = json!({"commandLine": "make -j 4", "options": {"cwd": "/w"}});
        let (own, text) = execution(&task(whole)).unwrap();
        assert_eq!(text, "make -j 4");
        assert_eq!(own.command.as_deref(), Some("make -j 4"));
        assert_eq!(own.cwd.as_deref(), Some("/w".as_ref()));
        let parts = json!({"command": "docker", "args": [
            "build", "my file", "'as is'", {"value": "a'b", "quoting": 2},
            {"value": "$HOME x", "quoting": 3}, {"value": "a b", "quoting": 1},
        ]});
        assert_eq!(
            line(parts).unwrap(),
            r#"docker build 'my file' 'as is' 'a'\''b' "$HOME x" a\ b"#
        );
        let process = json!({"process": "/bin/ls", "args": ["-l", "a b"]});
        let (own, _) = execution(&task(process)).unwrap();
        let args = vec!["-l".to_string(), "a b".to_string()];
        assert_eq!(own.program, Some(("/bin/ls".to_string(), args)));
        assert_eq!(own.command, None);
        assert_eq!(line(json!({})), None);
    }

    #[test]
    fn a_task_has_one_id() {
        let a = json!({"name": "a", "definition": {"type": "x"}, "source": {"extensionId": "e"}});
        let mut b = a.clone();
        assert_eq!(id_of(&a), id_of(&b));
        b["definition"]["file"] = json!("f");
        assert_ne!(id_of(&a), id_of(&b));
        assert_eq!(id_of(&json!({"id": "x"})), "x");
    }
}
