//! The extensions of the app: what is installed, and installing, updating, switching and
//! removing them. One state for all windows; the view is `extensions_view`.
use crate::{
    dialog::{DialogButton, DialogIcon, DialogSpec},
    documents::update_workbench,
    extension_commands::{self, ExtensionCommands},
    extension_points::Points,
    workbench::Workbench,
};
use futures::{
    FutureExt,
    future::{BoxFuture, Shared},
};
use gpui::{App, BorrowAppContext, Context, Global, PathPromptOptions, Window};
use nv_extensions::{
    Build, Curl, ExtensionId, Gallery, GalleryError, Installed, Release, Runtime, Store,
    gallery::this_target,
};
use nv_process::CancelToken;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

/// VS Code's wording (1.143.0), with the app's own name in it.
pub mod strings {
    pub const TRUST: &str = "Trust Publisher & Install";
    pub const TRUST_MORE: &str = "Trust Publishers & Install";
    pub const CANCEL: &str = "Cancel";

    pub fn question(publishers: &[String]) -> String {
        match publishers {
            [one] => format!("Do you trust the publisher \"{one}\"?"),
            [one, rest @ ..] => {
                let n = rest.len();
                let others = if n == 1 { "other" } else { "others" };
                format!("Do you trust the publisher \"{one}\" and {n} {others}?")
            }
            [] => String::new(),
        }
    }

    pub fn first(extension: &str, publisher: &str) -> String {
        format!(
            "The extension {extension} is published by {publisher}. This is the first extension you're installing from this publisher."
        )
    }

    pub fn no_control(publishers: usize) -> String {
        let whom = if publishers == 1 {
            "publisher"
        } else {
            "publishers"
        };
        format!(
            "notvscode has no control over the behavior of third-party extensions, including how they manage your personal data. Proceed only if you trust the {whom}."
        )
    }
}

/// The app's extensions. Without this global there are none, and the view says so (tests).
pub struct Extensions {
    store: Arc<Store>,
    gallery: Arc<Gallery>,
    /// Where pictures of the store are kept.
    pictures: PathBuf,
    installed: Arc<Vec<Installed>>,
    /// What is installed was read.
    read: bool,
    /// Newer versions the store has, by key.
    newer: HashMap<String, Release>,
    looked_for_newer: bool,
    /// What is being installed or removed, by key.
    busy: BTreeMap<String, CancelToken>,
    faces: HashMap<String, Arc<Path>>,
    /// What extensions keep, and the program that runs them.
    data: PathBuf,
    build: Option<Build>,
    runtime: Option<SharedRuntime>,
    pub(crate) commands: ExtensionCommands,
    pub(crate) points: Points,
}
impl Global for Extensions {}

impl Extensions {
    pub fn new(store: Store, gallery: Gallery, pictures: PathBuf) -> Extensions {
        Extensions {
            store: Arc::new(store),
            gallery: Arc::new(gallery),
            pictures,
            installed: Arc::default(),
            read: false,
            newer: HashMap::new(),
            looked_for_newer: false,
            busy: BTreeMap::new(),
            faces: HashMap::new(),
            data: PathBuf::new(),
            build: None,
            runtime: None,
            commands: ExtensionCommands::default(),
            points: Points::default(),
        }
    }

    /// With the program that runs extensions, `build` of it, and their data in `data`. Without
    /// it nothing an extension brings is run.
    pub fn with_runtime(mut self, data: PathBuf, build: Option<Build>) -> Extensions {
        (self.data, self.build) = (data, build);
        self
    }

    /// The user's own, and Open VSX. `None` without a home folder.
    pub fn of_user() -> Option<Extensions> {
        let home = PathBuf::from(std::env::var_os("HOME")?);
        let ours = nv_extensions::Version::parse(nv_extensions::VSCODE).ok()?;
        let ours_at = home.join("Library/Application Support/notvscode");
        let all = Extensions::new(
            Store::new(ours_at.join("extensions")),
            Gallery::new(Box::new(Curl::default()), this_target(), ours),
            home.join("Library/Caches/notvscode/extension-icons"),
        );
        Some(all.with_runtime(ours_at.join("extension-data"), Build::of_this_computer()))
    }

    pub(crate) fn is_read(&self) -> bool {
        self.read
    }

    /// What is installed, from the disk.
    pub(crate) fn read_now(&self) -> Vec<Installed> {
        self.store.installed()
    }

    pub fn installed(&self) -> &Arc<Vec<Installed>> {
        &self.installed
    }

    pub fn find(&self, id: &ExtensionId) -> Option<&Installed> {
        self.installed.iter().find(|e| e.manifest.id == *id)
    }

    /// Where extensions keep what is theirs.
    pub(crate) fn data(&self) -> &Path {
        &self.data
    }

    /// Whether the program that runs extensions is on this computer already.
    pub(crate) fn has_runtime(&self) -> bool {
        let dir = self.data.join("runtime");
        self.build
            .is_some_and(|b| Runtime::find(&dir, &b).is_some())
    }

    pub(crate) fn runs_code(&self) -> bool {
        self.build.is_some()
    }

    pub(crate) fn gallery(&self) -> Arc<Gallery> {
        self.gallery.clone()
    }

    pub fn is_busy(&self, id: &ExtensionId) -> bool {
        self.busy.contains_key(&id.key())
    }

    pub fn newer(&self, id: &ExtensionId) -> Option<&Release> {
        self.newer.get(&id.key())
    }

    pub(crate) fn face(&self, url: &str) -> Option<Arc<Path>> {
        self.faces.get(url).cloned()
    }
}

/// The program that runs extensions, once it is there; or why it is not.
type SharedRuntime = Shared<BoxFuture<'static, Result<Runtime, String>>>;

/// The program that runs extensions: found, or fetched for the first time. Every window that
/// asks meanwhile waits for the same one; after a failure the next to ask tries again.
pub(crate) fn extension_runtime(cx: &mut App) -> SharedRuntime {
    let all = cx.global::<Extensions>();
    if let Some(running) = &all.runtime
        && !matches!(running.peek(), Some(Err(_)))
    {
        return running.clone();
    }
    let (dir, build) = (all.data.join("runtime"), all.build);
    let gallery = all.gallery.clone();
    let task = cx.background_executor().spawn(async move {
        let build = build.ok_or("extensions do not run on this kind of computer")?;
        let never = CancelToken::new();
        Runtime::fetch(&dir, &build, gallery.net(), &never).map_err(|e| e.to_string())
    });
    let shared = task.boxed().shared();
    cx.update_global::<Extensions, _>(|all, _| all.runtime = Some(shared.clone()));
    shared
}

/// Reads what is installed (at the start, and after every change).
pub fn reload_extensions(cx: &mut App) {
    if !cx.has_global::<Extensions>() {
        return;
    }
    let store = cx.global::<Extensions>().store.clone();
    let task = cx
        .background_executor()
        .spawn(async move { store.installed() });
    cx.spawn(async move |cx| {
        let installed = task.await;
        nv_widgets::busy::update_app_when_free(cx, |cx| {
            extension_commands::sync(&installed, cx);
            cx.update_global::<Extensions, _>(|all, _| all.took(installed))
        })
        .await;
    })
    .detach();
}

/// Sets the app's extensions up: leftovers go, and what is installed is read.
pub fn load_extensions(extensions: Extensions, cx: &mut App) {
    let store = extensions.store.clone();
    cx.set_global(extensions);
    cx.background_executor()
        .spawn(async move { store.sweep() })
        .detach();
    reload_extensions(cx);
}

impl Extensions {
    fn took(&mut self, installed: Vec<Installed>) {
        self.newer.retain(|key, r| {
            let has = installed.iter().find(|e| e.manifest.id.key() == *key);
            has.is_some_and(|e| e.manifest.version < r.version)
        });
        self.installed = Arc::new(installed);
        self.read = true;
    }
}

impl Workbench {
    /// Gets the pictures at `urls` that are not there yet, in the background.
    pub(crate) fn want_extension_pictures(
        &mut self,
        mut urls: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(all) = cx.try_global::<Extensions>() else {
            return;
        };
        urls.retain(|u| !all.faces.contains_key(u));
        if urls.is_empty() {
            return;
        }
        let (gallery, dir) = (all.gallery.clone(), all.pictures.clone());
        let task = cx
            .background_executor()
            .spawn(async move { gallery.pictures(&urls, &dir) });
        cx.spawn(async move |_, cx| {
            let found = task.await;
            nv_widgets::busy::update_app_when_free(cx, |cx| {
                cx.update_global::<Extensions, _>(|all, _| {
                    let found = found.into_iter().map(|(u, p)| (u, Arc::from(p)));
                    all.faces.extend(found);
                })
            })
            .await;
        })
        .detach();
    }

    /// Asks the store for newer versions of what is installed. `again`: also when it was asked
    /// before in this run.
    pub(crate) fn look_for_extension_updates(&mut self, again: bool, cx: &mut Context<Self>) {
        let Some(all) = cx.try_global::<Extensions>() else {
            return;
        };
        if all.looked_for_newer && !again || all.installed.is_empty() {
            return;
        }
        let (gallery, installed) = (all.gallery.clone(), all.installed.clone());
        cx.update_global::<Extensions, _>(|all, _| all.looked_for_newer = true);
        let task = cx.background_executor().spawn(async move {
            let never = CancelToken::new();
            let newer = |e: &Installed| {
                let release = gallery.release(&e.manifest.id, &never).ok()?;
                // Somebody on finished versions is not moved to an unfinished one.
                let fits = !release.pre_release || !e.manifest.version.pre.is_empty();
                (fits && release.version > e.manifest.version).then_some(release)
            };
            let found: Vec<Release> = installed.iter().filter_map(newer).collect();
            found
        });
        cx.spawn(async move |_, cx| {
            let found = task.await;
            nv_widgets::busy::update_app_when_free(cx, |cx| {
                cx.update_global::<Extensions, _>(|all, _| {
                    all.newer = found.into_iter().map(|r| (r.id.key(), r)).collect();
                })
            })
            .await;
        })
        .detach();
    }

    /// Installs `id` from the store, or its newest version over an older one, with what it
    /// needs. Publishers the user has not trusted yet are asked about first.
    pub fn install_extension(
        &mut self,
        id: ExtensionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(all) = cx.try_global::<Extensions>() else {
            return;
        };
        if all.is_busy(&id) {
            return;
        }
        let have: HashSet<ExtensionId> = all
            .installed
            .iter()
            .map(|e| e.manifest.id.clone())
            .collect();
        let (gallery, store) = (all.gallery.clone(), all.store.clone());
        let cancel = CancelToken::new();
        cx.update_global::<Extensions, _>(|all, _| all.busy.insert(id.key(), cancel.clone()));
        let plan = {
            let (gallery, id, cancel) = (gallery.clone(), id.clone(), cancel.clone());
            cx.background_executor()
                .spawn(async move { gallery.plan(&id, &have, &cancel) })
        };
        cx.spawn_in(window, async move |this, cx| {
            let result = async {
                let plan = plan.await.map_err(|e| e.to_string())?;
                let mut strangers: Vec<String> = Vec::new();
                // The one that was asked for comes last in the plan, and first in the question.
                for r in plan.iter().rev() {
                    let who = r.id.publisher().to_string();
                    if !store.trusts(&who) && !strangers.contains(&who) {
                        strangers.push(who);
                    }
                }
                if !strangers.is_empty() {
                    let spec = trust_question(&id, &strangers);
                    let answer = update_workbench(&this, cx, |wb, window, cx| {
                        wb.show_dialog(spec, window, cx)
                    })
                    .await;
                    let yes = match answer {
                        Some(answer) => answer.await.button == Some(0),
                        None => false,
                    };
                    if !yes {
                        return Ok(());
                    }
                }
                let work = cx.background_executor().spawn(async move {
                    for who in &strangers {
                        store.trust(who).map_err(|e| e.to_string())?;
                    }
                    install(&gallery, &store, &plan, &cancel)
                });
                work.await
            }
            .await;
            let key = id.key();
            nv_widgets::busy::update_app_when_free(cx, |cx| {
                cx.update_global::<Extensions, _>(|all, _| all.busy.remove(&key));
                reload_extensions(cx);
            })
            .await;
            if let Err(why) = result {
                let text = format!("Unable to install extension '{id}': {why}");
                update_workbench(&this, cx, |wb, _, cx| wb.notify_error(text, cx)).await;
            }
        })
        .detach();
    }

    /// Stops installing `id`.
    pub fn cancel_extension(&mut self, id: &ExtensionId, cx: &mut Context<Self>) {
        let all = cx.try_global::<Extensions>();
        if let Some(cancel) = all.and_then(|a| a.busy.get(&id.key())) {
            cancel.cancel();
        }
    }

    /// Runs `change` on the store in the background; an error is shown as `what` and its reason.
    fn change_extensions(
        &mut self,
        what: String,
        change: impl FnOnce(&Store, &nv_extensions::Version) -> Result<(), String> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(all) = cx.try_global::<Extensions>() else {
            return;
        };
        let (store, ours) = (all.store.clone(), all.gallery.version().clone());
        let task = cx
            .background_executor()
            .spawn(async move { change(&store, &ours) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            nv_widgets::busy::update_app_when_free(cx, reload_extensions).await;
            if let Err(why) = result {
                let text = format!("{what}: {why}");
                update_workbench(&this, cx, |wb, _, cx| wb.notify_error(text, cx)).await;
            }
        })
        .detach();
    }

    pub fn uninstall_extension(
        &mut self,
        id: ExtensionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let what = format!("Unable to uninstall extension '{id}'");
        let change = move |store: &Store, _: &_| store.uninstall(&id).map_err(|e| e.to_string());
        self.change_extensions(what, change, window, cx);
    }

    pub fn enable_extension(
        &mut self,
        id: ExtensionId,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let what = format!("Unable to change extension '{id}'");
        let change =
            move |store: &Store, _: &_| store.set_enabled(&id, on).map_err(|e| e.to_string());
        self.change_extensions(what, change, window, cx);
    }

    /// `workbench.extensions.action.installVSIX`: a package file the user picks.
    pub fn install_extension_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Install".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            update_workbench(&this, cx, |wb, window, cx| {
                wb.install_extension_package(path, window, cx)
            })
            .await;
        })
        .detach();
    }

    /// Installs the package file at `path`: picking it is the user's word for its publisher.
    pub fn install_extension_package(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let what = format!("Unable to install '{}'", crate::folder::folder_name(&path));
        let change = move |store: &Store, ours: &nv_extensions::Version| {
            let done = store.install(&path, None, ours);
            done.map(drop).map_err(|e| e.to_string())
        };
        self.change_extensions(what, change, window, cx);
    }
}

/// Downloads and unpacks `plan`, in its order.
fn install(
    gallery: &Gallery,
    store: &Store,
    plan: &[Release],
    cancel: &CancelToken,
) -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    // All of them are here before the first is installed: half a set helps nobody.
    let package = |i: usize| dir.path().join(format!("{i}.vsix"));
    for (i, release) in plan.iter().enumerate() {
        match gallery.download(release, &package(i), cancel) {
            Err(GalleryError::Fetch(nv_extensions::FetchError::Cancelled)) => return Ok(()),
            other => other.map_err(|e| e.to_string())?,
        }
    }
    for (i, release) in plan.iter().enumerate() {
        store
            .install(&package(i), Some(&release.id), gallery.version())
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn trust_question(id: &ExtensionId, strangers: &[String]) -> DialogSpec {
    let button = |label: &str, id: u32| DialogButton {
        label: label.into(),
        sublabel: None,
        id,
    };
    let yes = if strangers.len() == 1 {
        strings::TRUST
    } else {
        strings::TRUST_MORE
    };
    let mut details = vec![strings::first(id.name(), &strangers[0])];
    if strangers.len() > 1 {
        details.push(format!(
            "It needs extensions of other publishers: {}.",
            strangers[1..].join(", ")
        ));
    }
    details.push(strings::no_control(strangers.len()));
    DialogSpec {
        message: strings::question(strangers),
        details,
        icon: Some(DialogIcon::Warning),
        buttons: vec![button(yes, 0)],
        cancel: Some(button(strings::CANCEL, 1)),
        checkbox: None,
        disable_close: false,
    }
}
