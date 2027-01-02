//! The window's extension host: when it runs, and what it hears of the window.
//!
//! It is a program of its own (`nv_exthost`), started only when an extension that is installed
//! and allowed here has a reason to run: a file of its language is open, the folder has what it
//! looks for, or it starts with every window. Everything that could block happens in the
//! background; what comes back waits in one mailbox and is taken in batches, so a busy extension
//! cannot hold up a frame. What extensions ask for is in `exthost_requests`.
use crate::{
    documents::{DocId, update_workbench},
    extensions::Extensions,
    exthost_requests::{Asked, Desk},
    workbench::Workbench,
};
use gpui::{Context, Task, Window};
use nv_extensions::{Installed, Memory, Runtime, session};
use nv_exthost::{Arg, Event, Host, Request, dto};
use nv_lsp::lsp;
use nv_text::{ChangeSet, LineEnding, Rope};
use nv_workspace::notifications::{NotificationId, Progress, Severity};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

/// VS Code starts a host that died again, unless it died this often within [`CRASH_SPAN`].
const CRASHES: usize = 3;
const CRASH_SPAN: Duration = Duration::from_secs(5 * 60);
/// What may wait in the mailbox, and how much of it one turn on the window's thread takes.
const MAILBOX: usize = 1024;
const BATCH: usize = 128;
/// How long the user's login shell may take to tell its environment.
const SHELL_LIMIT: Duration = Duration::from_secs(10);

/// What the background has for the window.
enum Mail {
    /// The program that runs extensions is being fetched, for the first time.
    Fetching(u64),
    /// Something changed: see whether the host should run.
    Look,
    /// Whether the folder has what an extension looks for.
    FolderWants(u64, bool),
    Started(u64, Result<(Host, async_channel::Receiver<Event>), String>),
    Asked(u64, Request),
    Ended(u64),
}

/// What the running host was started for; anything else needs a new one.
#[derive(Clone, Debug, PartialEq)]
struct For {
    folder: Option<PathBuf>,
    trusted: bool,
    extensions: Arc<Vec<Installed>>,
}

/// What a [`For`] follows from.
#[derive(Clone)]
struct Seen {
    folder: Option<PathBuf>,
    trusted: bool,
    installed: Arc<Vec<Installed>>,
}

impl Seen {
    fn same(&self, other: &Seen) -> bool {
        self.folder == other.folder
            && self.trusted == other.trusted
            && Arc::ptr_eq(&self.installed, &other.installed)
    }
}

enum State {
    Off,
    Starting {
        _work: Task<()>,
    },
    On(Box<Running>),
    /// It died too often, or could not be started; only a change or the user starts it again.
    Broken,
}

pub(crate) struct ExtensionHost {
    mail: async_channel::Sender<Mail>,
    look: bool,
    state: State,
    /// What `state` is about, and what it was worked out from.
    of: Option<For>,
    seen: Option<Seen>,
    /// Counts the starts (and stops): mail of an earlier one is thrown away.
    run: u64,
    /// Whether the folder has what somebody looks for; asked once for each `of`.
    folder_wants: Option<bool>,
    crashes: Vec<Instant>,
    /// Commands that wait for the host to start.
    commands: Vec<(String, Vec<Value>)>,
    /// What happened meanwhile (activation events).
    events: Vec<String>,
    /// The notification about what is being fetched.
    fetching: Option<NotificationId>,
    _pump: Task<()>,
}

/// A document as the host knows it.
pub(crate) struct Known {
    pub(crate) uri: Value,
    /// Its file, or the name of one without.
    pub(crate) path: PathBuf,
    pub(crate) language: String,
    pub(crate) version: i32,
    pub(crate) text: Rope,
    pub(crate) dirty: bool,
}

/// An editor as the host knows it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Shown {
    pub(crate) id: String,
    pub(crate) uri: Value,
    tab_size: u32,
    spaces: bool,
    selections: Value,
}

/// Something an extension offers for the files its `selector` fits.
#[derive(Clone, Debug)]
pub(crate) struct Provider {
    pub(crate) handle: i64,
    pub(crate) selector: Value,
    /// The extension's id.
    pub(crate) extension: String,
    /// What was registered with it besides (the kinds of code actions).
    pub(crate) more: Value,
}

/// What kind of thing a [`Provider`] provides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Offer {
    Format,
    FormatRange,
    CodeAction,
    Completion,
    Hover,
    CodeLens,
}

/// A started host, and what its extensions have set up here.
pub(crate) struct Running {
    pub(crate) host: Arc<Host>,
    _reader: Task<()>,
    pub(crate) known: HashMap<DocId, Known>,
    pub(crate) shown: Vec<Shown>,
    active: Option<String>,
    told: HashSet<String>,
    pub(crate) offers: Vec<(Offer, Provider)>,
    pub(crate) commands: BTreeSet<String>,
    /// The collections of problems.
    pub(crate) owners: HashSet<String>,
    pub(crate) asked: Asked,
    pub(crate) lists: crate::exthost_providers::Lists,
    /// The lists of suggestions, and for each document those of its code lenses.
    pub(crate) words: crate::exthost_providers::Lists,
    pub(crate) lenses: HashMap<DocId, Vec<(i64, i64)>>,
    pub(crate) screen: crate::exthost_screen::Screen,
    pub(crate) sessions: crate::exthost_quick::Sessions,
    pub(crate) texts: crate::exthost_documents::Texts,
    pub(crate) terminals: crate::exthost_terminals::Terminals,
    pub(crate) accounts: crate::exthost_accounts::Accounts,
    pub(crate) decorations: crate::exthost_decorations::Decorations,
}

impl Running {
    /// Calls a function of the host that returns nothing.
    pub(crate) fn tell(&self, actor: &str, method: &str, args: Vec<Value>) {
        drop(
            self.host
                .call(actor, method, args.into_iter().map(Arg::Json).collect()),
        );
    }
}

impl ExtensionHost {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Workbench>) -> Self {
        let (mail, incoming) = async_channel::bounded(MAILBOX);
        let pump = cx.spawn_in(window, async move |this, cx| {
            while let Ok(first) = incoming.recv().await {
                let mut batch = vec![first];
                while batch.len() < BATCH
                    && let Ok(next) = incoming.try_recv()
                {
                    batch.push(next);
                }
                let done = update_workbench(&this, cx, |wb, window, cx| {
                    for mail in batch {
                        wb.exthost_mail(mail, window, cx);
                    }
                    if std::mem::take(&mut wb.exthost.look) {
                        wb.exthost_look(window, cx);
                    }
                })
                .await;
                if done.is_none() {
                    break;
                }
            }
        });
        Self {
            mail,
            look: false,
            state: State::Off,
            of: None,
            seen: None,
            run: 0,
            folder_wants: None,
            crashes: Vec::new(),
            commands: Vec::new(),
            events: Vec::new(),
            fetching: None,
            _pump: pump,
        }
    }

    /// Has the window see soon whether the host should run, and for whom.
    pub(crate) fn changed(&mut self) {
        // A full mailbox is being read, and its reader looks at the flag.
        if !std::mem::replace(&mut self.look, true) {
            let _ = self.mail.try_send(Mail::Look);
        }
    }

    /// `workbench.action.restartExtensionHost`: whoever should run starts anew.
    pub(crate) fn restart(&mut self) {
        (self.of, self.seen) = (None, None);
        self.changed();
    }

    /// The documents extensions have, with the version each has there.
    pub(crate) fn versions(&self) -> impl Iterator<Item = (DocId, &Path, i32)> {
        let known = self.on().into_iter().flat_map(|on| &on.known);
        known.map(|(id, k)| (*id, k.path.as_path(), k.version))
    }

    /// The number of this start of the host.
    pub(crate) fn run(&self) -> u64 {
        self.run
    }

    pub(crate) fn is_starting(&self) -> bool {
        matches!(self.state, State::Starting { .. })
    }

    pub(crate) fn on(&self) -> Option<&Running> {
        match &self.state {
            State::On(r) => Some(r),
            _ => None,
        }
    }

    pub(crate) fn on_mut(&mut self) -> Option<&mut Running> {
        match &mut self.state {
            State::On(r) => Some(r),
            _ => None,
        }
    }

    fn known(&mut self, id: DocId) -> Option<(&Host, &mut Known)> {
        let on = self.on_mut()?;
        Some((&on.host, on.known.get_mut(&id)?))
    }

    /// The offers of kind `what` for a file, the best fit first and the latest among equals
    /// (`LanguageFeatureRegistry.ordered`).
    pub(crate) fn offers(&self, what: Offer, uri: &Value, language: &str) -> Vec<&Provider> {
        let Some(on) = self.on() else {
            return Vec::new();
        };
        let fits = |(kind, p): &&(Offer, Provider)| {
            *kind == what && dto::score(&p.selector, uri, language) > 0
        };
        let mut all: Vec<&Provider> = on.offers.iter().filter(fits).map(|(_, p)| p).collect();
        all.sort_by_key(|p| {
            let score = dto::score(&p.selector, uri, language);
            std::cmp::Reverse((score, p.handle))
        });
        all
    }
}

/// The user's environment as extensions get it.
fn environment() -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
    let mut env: std::collections::BTreeMap<_, _> = std::env::vars_os().collect();
    let read = nv_shell_env::resolved_within(SHELL_LIMIT);
    for (k, v) in read.into_iter().flatten() {
        env.insert(k.into(), v.into());
    }
    env.into_iter().collect()
}

pub(crate) fn document(known: &Known) -> Value {
    let text = known.text.to_string();
    let lines: Vec<&str> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    json!({
        "uri": known.uri, "versionId": known.version, "lines": lines,
        "EOL": eol(&known.text), "languageId": known.language, "isDirty": known.dirty,
        "encoding": "utf8",
    })
}

pub(crate) fn eol(text: &Rope) -> &'static str {
    match LineEnding::detect(text) {
        LineEnding::CrLf => "\r\n",
        _ => "\n",
    }
}

fn editor(e: &Shown) -> Value {
    json!({
        "id": e.id, "documentUri": e.uri, "options": options(e),
        "selections": e.selections, "visibleRanges": [], "editorPosition": 0,
    })
}

fn options(e: &Shown) -> Value {
    json!({
        "tabSize": e.tab_size, "indentSize": e.tab_size, "originalIndentSize": e.tab_size,
        "insertSpaces": e.spaces, "cursorStyle": 1, "lineNumbers": 1,
    })
}

impl Workbench {
    fn exthost_mail(&mut self, mail: Mail, window: &mut Window, cx: &mut Context<Self>) {
        let run = self.exthost.run;
        match mail {
            Mail::Look => self.exthost.look = true,
            Mail::FolderWants(of, yes) if of == run => {
                self.exthost.folder_wants = Some(yes);
                self.exthost.look = true;
            }
            Mail::Fetching(of) if of == run => self.exthost_fetching(cx),
            Mail::Started(of, Ok((host, events))) if of == run => {
                self.exthost_fetched(cx);
                self.exthost_started(host, events, cx)
            }
            Mail::Started(of, Err(why)) if of == run => {
                tracing::warn!(%why, "the extension host did not start");
                self.exthost_fetched(cx);
                self.exthost.state = State::Broken;
                self.exthost.commands.clear();
                self.exthost.events.clear();
                self.notify_error(format!("Extensions could not be started: {why}"), cx);
            }
            Mail::Asked(of, request) if of == run => self.exthost_asked(request, window, cx),
            Mail::Ended(of) if of == run => self.exthost_ended(window, cx),
            _ => {}
        }
    }

    /// What decides who would run now.
    fn exthost_seen(&self, cx: &Context<Self>) -> Option<Seen> {
        // Problems and edits go through the window's language servers' state.
        self.lsp.as_ref()?;
        let all = cx.try_global::<Extensions>().filter(|a| a.runs_code())?;
        Some(Seen {
            folder: self.folder.clone(),
            trusted: self.is_workspace_trusted(),
            installed: all.installed().clone(),
        })
    }

    fn exthost_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let seen = self.exthost_seen(cx);
        let same = match (&seen, &self.exthost.seen) {
            (Some(a), Some(b)) => a.same(b),
            (a, b) => a.is_none() && b.is_none() && self.exthost.of.is_none(),
        };
        if !same {
            let wanted = seen.as_ref().and_then(|seen| {
                let run = session::runnable(&seen.installed, seen.trusted);
                let extensions: Vec<Installed> = run.into_iter().cloned().collect();
                (!extensions.is_empty()).then(|| For {
                    folder: seen.folder.clone(),
                    trusted: seen.trusted,
                    extensions: Arc::new(extensions),
                })
            });
            self.exthost.seen = seen;
            if wanted != self.exthost.of || wanted.is_none() {
                self.exthost_stop(window, cx);
                self.exthost.of = wanted;
                self.exthost.crashes.clear();
            }
        }
        let Some(of) = self.exthost.of.clone() else {
            return;
        };
        match self.exthost.state {
            State::Broken | State::Starting { .. } => return,
            State::On(_) => return self.exthost_tell_languages(),
            State::Off => {}
        }
        let run = self.exthost.run;
        let who: Vec<&Installed> = of.extensions.iter().collect();
        let open = self.exthost_languages(cx);
        let wants = open
            .iter()
            .any(|l| session::waits_for(&who, &format!("onLanguage:{l}")));
        match self.exthost.folder_wants {
            _ if wants => self.exthost_start(of, cx),
            Some(true) => self.exthost_start(of, cx),
            Some(false) => {}
            None => {
                self.exthost.folder_wants = Some(false);
                let mail = self.exthost.mail.clone();
                cx.background_executor()
                    .spawn(async move {
                        let who: Vec<&Installed> = of.extensions.iter().collect();
                        let yes = session::starts_at_once(&who, of.folder.as_deref());
                        let _ = mail.send(Mail::FolderWants(run, yes)).await;
                    })
                    .detach();
            }
        }
    }

    /// The languages of the open files.
    fn exthost_languages(&self, cx: &Context<Self>) -> BTreeSet<String> {
        let Some(lsp) = &self.lsp else {
            return BTreeSet::new();
        };
        let of = |(id, path): (&DocId, &PathBuf)| {
            let view = self.doc(*id)?.primary_view().read(cx);
            Some(crate::lsp::language_id(path, view.editor(), cx))
        };
        lsp.open.iter().filter_map(of).collect()
    }

    /// Starts the host to run command `id` in it. Whether that is possible.
    pub(crate) fn exthost_start_for(
        &mut self,
        id: &str,
        given: Vec<Value>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.exthost.on().is_some() || !self.exthost_wants(&format!("onCommand:{id}"), cx) {
            return false;
        }
        self.exthost.commands.push((id.to_string(), given));
        true
    }

    /// Something happened that extensions can wait for: starts those that do, and the host when
    /// it has to be. Whether there is a host for it.
    pub(crate) fn exthost_wants(&mut self, event: &str, cx: &mut Context<Self>) -> bool {
        if let Some(on) = self.exthost.on() {
            let args = vec![json!(event), json!(0)];
            on.tell("ExtHostExtensionService", "$activateByEvent", args);
            return true;
        }
        let Some(of) = self.exthost.of.clone() else {
            return false;
        };
        let who: Vec<&Installed> = of.extensions.iter().collect();
        if !session::waits_for(&who, event) {
            return false;
        }
        match self.exthost.state {
            State::Off => self.exthost_start(of, cx),
            State::Starting { .. } => {}
            State::On(_) | State::Broken => return false,
        }
        self.exthost.events.push(event.to_string());
        true
    }

    fn exthost_start(&mut self, of: For, cx: &mut Context<Self>) {
        let Some(all) = cx.try_global::<Extensions>() else {
            return;
        };
        let data = all.data().to_path_buf();
        let there = all.has_runtime();
        let runtime = crate::extensions::extension_runtime(cx);
        self.exthost.run += 1;
        let (run, mail) = (self.exthost.run, self.exthost.mail.clone());
        let id = self.backup_id();
        let work = cx.background_executor().spawn(async move {
            let started = async {
                if !there {
                    let _ = mail.send(Mail::Fetching(run)).await;
                }
                let runtime: Runtime = runtime.await?;
                let who: Vec<&Installed> = of.extensions.iter().collect();
                let logs = data.join("logs").join(&id);
                // A new run, new logs; only the last ones are of use to anybody.
                let _ = std::fs::remove_dir_all(&logs);
                for dir in [&logs, &data.join("globalStorage")] {
                    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                }
                let place = session::Place {
                    runtime: &runtime,
                    folder: of.folder.as_deref(),
                    id: &id,
                    data: &data,
                    logs: &logs,
                    home: nv_shell_env::neutral_dir(),
                    env: environment(),
                };
                Host::start(session::launch(place, &who)).map_err(|e| e.to_string())
            }
            .await;
            let _ = mail.send(Mail::Started(run, started)).await;
        });
        self.exthost.state = State::Starting { _work: work };
    }

    fn exthost_fetching(&mut self, cx: &mut Context<Self>) {
        let text = format!(
            "Getting the program that runs extensions ({} MB, only this once)...",
            nv_extensions::runtime::MEGABYTES
        );
        let mut spec = crate::notifications::spec_of(Severity::Info, text);
        spec.progress = Some(Progress::Infinite);
        self.exthost.fetching = self.notify(spec, cx);
    }

    fn exthost_fetched(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.exthost.fetching.take() {
            self.exthost_close_note(id, cx);
        }
    }

    /// Ends the host and takes back everything its extensions have shown.
    fn exthost_stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.exthost.run += 1;
        self.exthost.folder_wants = None;
        self.exthost_fetched(cx);
        // One that is being started is dropped, and so ended, when its mail is thrown away.
        let State::On(on) = std::mem::replace(&mut self.exthost.state, State::Off) else {
            return;
        };
        for owner in &on.owners {
            self.exthost_problems_gone(owner, cx);
        }
        self.exthost_withdraw(on.asked, window, cx);
        self.exthost_clear_screen(on.screen, cx);
        self.exthost_undecorate(on.decorations, cx);
        self.exthost_drop_terminals(on.terminals, cx);
        if on.offers.iter().any(|(what, _)| *what == Offer::CodeLens) {
            self.code_lens_restart_all(cx);
        }
        if self.quick_is_extensions() {
            self.close_quick(window, cx);
        }
        cx.notify();
    }

    /// The host died by itself.
    fn exthost_ended(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.exthost_stop(window, cx);
        let now = Instant::now();
        let crashes = &mut self.exthost.crashes;
        crashes.retain(|c| now.duration_since(*c) < CRASH_SPAN);
        crashes.push(now);
        if crashes.len() < CRASHES {
            tracing::warn!("the extension host ended; starting it again");
            self.exthost.changed();
        } else {
            self.exthost.state = State::Broken;
            let text = format!(
                "Extension host terminated unexpectedly {CRASHES} times within the last 5 minutes."
            );
            self.notify_error(text, cx);
        }
    }

    fn exthost_started(
        &mut self,
        host: Host,
        events: async_channel::Receiver<Event>,
        cx: &mut Context<Self>,
    ) {
        let Some(of) = &self.exthost.of else { return };
        let (run, mail) = (self.exthost.run, self.exthost.mail.clone());
        let id = self.backup_id();
        let data = cx
            .try_global::<Extensions>()
            .map(|a| a.data().to_path_buf());
        let memory = Memory::new(
            &data.unwrap_or_default(),
            of.folder.is_some().then_some(id.as_str()),
        );
        let workspace = session::workspace(of.folder.as_deref(), &id);
        let trusted = of.trusted;
        let mut desk = Desk::new(memory, of.folder.clone(), self.output_hub());
        let reader = cx.background_executor().spawn(async move {
            while let Ok(event) = events.recv().await {
                let mail_now = match event {
                    Event::Closed => Mail::Ended(run),
                    Event::Request(r) => match desk.answer(r) {
                        None => continue,
                        Some(r) => Mail::Asked(run, r),
                    },
                };
                if mail.send(mail_now).await.is_err() {
                    return;
                }
            }
        });
        let on = Box::new(Running {
            host: Arc::new(host),
            _reader: reader,
            known: HashMap::new(),
            shown: Vec::new(),
            active: None,
            told: HashSet::new(),
            offers: Vec::new(),
            commands: BTreeSet::new(),
            owners: HashSet::new(),
            decorations: Default::default(),
            asked: Asked::default(),
            lists: Default::default(),
            words: Default::default(),
            accounts: Default::default(),
            lenses: HashMap::new(),
            screen: Default::default(),
            sessions: Default::default(),
            texts: Default::default(),
            terminals: Default::default(),
        });
        let settings = self.exthost_configuration();
        on.tell(
            "ExtHostConfiguration",
            "$initializeConfiguration",
            vec![settings],
        );
        let args = vec![workspace, json!(trusted)];
        on.tell("ExtHostWorkspace", "$initializeWorkspace", args);
        self.exthost.state = State::On(on);
        let open: Vec<DocId> = self
            .lsp
            .iter()
            .flat_map(|l| l.open.keys().copied())
            .collect();
        for id in open {
            // What was typed since the last change that was sent is in the text already.
            self.lsp_changed(id, cx);
            self.exthost_opened(id, cx);
        }
        self.exthost_editors(cx);
        self.exthost_tell_terminals(cx);
        for event in std::mem::take(&mut self.exthost.events) {
            self.exthost_wants(&event, cx);
        }
        for (id, given) in std::mem::take(&mut self.exthost.commands) {
            self.exthost_run(&id, given, cx);
        }
    }

    /// The settings as extensions read them.
    fn exthost_configuration(&self) -> Value {
        let Some(of) = &self.exthost.of else {
            return Value::Null;
        };
        let mut defaults = session::default_settings(of.extensions.iter());
        let [ours, user, folder] = self.settings.layers_json();
        // The app's own defaults are those the app really uses.
        defaults.extend(ours);
        // Which of a folder's settings are harmless an extension alone knows: a folder that is
        // not trusted has no say at all.
        let folder = if of.trusted { folder } else { Map::new() };
        session::configuration(&defaults, &user, &folder)
    }

    /// The settings changed.
    pub(crate) fn exthost_settings_changed(&self) {
        let Some(on) = self.exthost.on() else { return };
        let config = self.exthost_configuration();
        let all = |layer: &str| {
            config[layer]["keys"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        };
        let keys: Vec<Value> = ["defaults", "userLocal", "workspace"]
            .into_iter()
            .flat_map(all)
            .collect();
        let change = json!({"keys": keys, "overrides": []});
        on.tell(
            "ExtHostConfiguration",
            "$acceptConfigurationChanged",
            vec![config, change],
        );
    }

    fn exthost_tell_languages(&mut self) {
        let Some(on) = self.exthost.on_mut() else {
            return;
        };
        let languages: BTreeSet<String> = on.known.values().map(|k| k.language.clone()).collect();
        for language in languages {
            // VS Code sends both, in this order (`LanguageService.onDidRequestBasicLanguageFeatures`).
            let event = format!("onLanguage:{language}");
            if on.told.insert(event.clone()) {
                for event in ["onLanguage".to_string(), event] {
                    let args = vec![json!(event), json!(0)];
                    on.tell("ExtHostExtensionService", "$activateByEvent", args);
                }
            }
        }
    }

    /// A file document is ready, or has another path or language than before.
    pub(crate) fn exthost_opened(&mut self, id: DocId, cx: &mut Context<Self>) {
        // It may be what an extension has been waiting for.
        self.exthost.changed();
        if self.exthost.on().is_none() {
            return;
        }
        self.exthost_closed(id);
        self.exthost_add(id, cx);
        self.exthost_editors(cx);
        self.exthost_tell_languages();
    }

    /// Tells the host of a document.
    pub(crate) fn exthost_add(&mut self, id: DocId, cx: &mut Context<Self>) {
        let (Some((uri, path)), Some(doc)) = (self.exthost_uri_of(id), self.doc(id)) else {
            return;
        };
        let editor = doc.primary_view().read(cx).editor();
        let mut known = Known {
            uri: uri.clone(),
            language: crate::lsp::language_id(&path, editor, cx),
            path,
            version: 1,
            text: editor.rope().clone(),
            dirty: doc.is_dirty(cx),
        };
        // An extension may have it open already: for that it goes on as the same document.
        let loose = self.exthost_take_loose(&uri);
        let Some(on) = self.exthost.on_mut() else {
            return;
        };
        if let Some(mut loose) = loose {
            if loose.language != known.language {
                let args = vec![uri, json!(known.language)];
                on.tell("ExtHostDocuments", "$acceptModelLanguageChanged", args);
                loose.language = known.language;
            }
            if loose.text != known.text {
                let change =
                    crate::exthost_documents::replace(&mut loose, &known.text, known.dirty);
                on.tell("ExtHostDocuments", "$acceptModelChanged", change);
            }
            known = loose;
        } else {
            let delta = json!({"addedDocuments": [document(&known)]});
            on.tell(
                "ExtHostDocumentsAndEditors",
                "$acceptDocumentsAndEditorsDelta",
                vec![delta],
            );
        }
        on.known.insert(id, known);
    }

    /// A document closed; its editors go with it.
    pub(crate) fn exthost_closed(&mut self, id: DocId) {
        let Some(on) = self.exthost.on_mut() else {
            return;
        };
        let Some(known) = on.known.remove(&id) else {
            return;
        };
        let (gone, left): (Vec<Shown>, Vec<Shown>) = std::mem::take(&mut on.shown)
            .into_iter()
            .partition(|e| e.uri == known.uri);
        on.shown = left;
        let gone: Vec<String> = gone.into_iter().map(|e| e.id).collect();
        let mut delta = json!({
            "removedDocuments": [known.uri], "removedEditors": gone,
        });
        if on.active.as_ref().is_some_and(|a| gone.contains(a)) {
            on.active = None;
            delta["newActiveEditor"] = Value::Null;
        }
        on.tell(
            "ExtHostDocumentsAndEditors",
            "$acceptDocumentsAndEditorsDelta",
            vec![delta],
        );
        self.exthost_keep_lenses(id, Vec::new());
    }

    /// A document's text changed by `changes` into `after`.
    pub(crate) fn exthost_edited(
        &mut self,
        id: DocId,
        changes: &[ChangeSet],
        after: &Rope,
        cx: &mut Context<Self>,
    ) {
        let dirty = self.doc(id).is_some_and(|d| d.is_dirty(cx));
        let Some((host, known)) = self.exthost.known(id) else {
            return;
        };
        known.dirty = dirty;
        for change in changes {
            if change.len_before() != known.text.len_bytes() {
                break;
            }
            let events = nv_lsp::content_changes(&known.text, change);
            known.version += 1;
            let before = &known.text;
            let offset = |p: lsp::Position| before.byte_to_utf16(nv_lsp::to_offset(before, p));
            let e = dto::content_changed(&events, known.version, eol(before), offset);
            let args = [known.uri.clone(), e, json!(dirty)];
            drop(host.call(
                "ExtHostDocuments",
                "$acceptModelChanged",
                args.map(Arg::Json).to_vec(),
            ));
            if change.apply(&mut known.text).is_err() {
                break;
            }
        }
        // An edit was missed: the document starts over, or every later edit would be wrong.
        if known.text.len_bytes() != after.len_bytes() {
            tracing::warn!("extensions missed an edit; sending the document again");
            self.exthost_opened(id, cx);
        }
    }

    /// A document was written.
    pub(crate) fn exthost_saved(&mut self, id: DocId, cx: &mut Context<Self>) {
        let dirty = self.doc(id).is_some_and(|d| d.is_dirty(cx));
        let Some((_, known)) = self.exthost.known(id) else {
            return;
        };
        known.dirty = dirty;
        let uri = known.uri.clone();
        if let Some(on) = self.exthost.on() {
            on.tell("ExtHostDocuments", "$acceptModelSaved", vec![uri.clone()]);
            let args = vec![uri, json!(dirty)];
            on.tell("ExtHostDocuments", "$acceptDirtyStateChanged", args);
        }
    }

    /// Tells the host which editors are on screen, which one is active and what is selected.
    pub(crate) fn exthost_editors(&mut self, cx: &mut Context<Self>) {
        if self.exthost.on().is_none() {
            return;
        }
        self.exthost_sync_others(cx);
        let mut now: Vec<Shown> = Vec::new();
        let mut active = None;
        let front = self.groups.active_group().id;
        for group in self.groups.groups() {
            let Some(doc) = group.active_doc().and_then(|id| self.doc(id)) else {
                continue;
            };
            let known = self.exthost.on().and_then(|on| on.known.get(&doc.id));
            let (Some(known), Some(view)) = (known, doc.view_in(group.id)) else {
                continue;
            };
            let editor = view.read(cx).editor();
            let rope = editor.rope();
            let at = |byte: usize| {
                let p = nv_lsp::to_position(&rope, byte);
                (u64::from(p.line) + 1, u64::from(p.character) + 1)
            };
            let selections = editor.selections();
            let one = |s: &nv_text::SelRange| {
                let ((al, ac), (hl, hc)) = (at(s.anchor), at(s.head));
                json!({
                    "selectionStartLineNumber": al, "selectionStartColumn": ac,
                    "positionLineNumber": hl, "positionColumn": hc,
                })
            };
            let first = selections.primary();
            // The first is the one that counts for an extension.
            let others = selections.ranges().iter().filter(|s| *s != first);
            let all: Vec<Value> = std::iter::once(one(first)).chain(others.map(one)).collect();
            let id = format!("editor{}", view.entity_id().as_u64());
            if group.id == front {
                active = Some(id.clone());
            }
            now.push(Shown {
                id,
                uri: known.uri.clone(),
                tab_size: editor.options.tab_size,
                spaces: editor.options.insert_spaces,
                selections: Value::Array(all),
            });
        }
        let Some(on) = self.exthost.on_mut() else {
            return;
        };
        let same = |a: &Shown, b: &Shown| a.id == b.id && a.uri == b.uri;
        let gone: Vec<&str> = on
            .shown
            .iter()
            .filter(|e| !now.iter().any(|n| same(n, e)))
            .map(|e| &*e.id)
            .collect();
        let new: Vec<Value> = now
            .iter()
            .filter(|n| !on.shown.iter().any(|e| same(n, e)))
            .map(editor)
            .collect();
        if !gone.is_empty() || !new.is_empty() || active != on.active {
            let mut delta = json!({"removedEditors": gone, "addedEditors": new});
            if active != on.active {
                delta["newActiveEditor"] = json!(active);
            }
            on.tell(
                "ExtHostDocumentsAndEditors",
                "$acceptDocumentsAndEditorsDelta",
                vec![delta],
            );
        }
        for n in &now {
            let Some(was) = on.shown.iter().find(|e| same(n, e)) else {
                continue;
            };
            if was != n {
                let change = json!({
                    "options": options(n), "visibleRanges": null,
                    "selections": {"selections": n.selections, "source": null},
                });
                let args = vec![json!(n.id), change];
                on.tell("ExtHostEditors", "$acceptEditorPropertiesChanged", args);
            }
        }
        on.shown = now;
        on.active = active;
        self.exthost_answer_waiting(cx);
    }
}
