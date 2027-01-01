//! Profile photos in the Git views, over the initials everybody has. They are looked up once
//! per person and repository, in the background ([`nv_scm::photos`]).
use crate::workbench::Workbench;
use gpui::{App, BorrowAppContext, Context, Global, Window};
use nv_scm::{
    Repository,
    photos::{Tools, Want, photos},
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

/// People looked up in one go: more wait, so that the first are soon there.
const ROUND: usize = 100;

pub type Source = Arc<dyn Fn(&Repository, &[Want]) -> Vec<(String, PathBuf)> + Send + Sync>;

/// The photos found so far. Without this global no photo is looked for (tests).
pub struct Photos {
    source: Source,
    faces: HashMap<String, Arc<Path>>,
    asked: HashSet<(PathBuf, String)>,
    waiting: Vec<(PathBuf, Want)>,
    running: bool,
}
impl Global for Photos {}

impl Photos {
    pub fn new(source: Source) -> Photos {
        Photos {
            source,
            faces: HashMap::new(),
            asked: HashSet::new(),
            waiting: Vec::new(),
            running: false,
        }
    }

    /// Whether the photo of `email` was found.
    pub fn has(&self, email: &str) -> bool {
        self.faces.contains_key(&email.to_lowercase())
    }

    /// From GitHub, with the programs of this Mac.
    pub fn installed() -> Photos {
        Photos::new(Arc::new(|repo, wants| match Tools::find() {
            Some(tools) => photos(repo, &tools, wants),
            None => Vec::new(),
        }))
    }
}

fn hidden(cx: &App) -> bool {
    crate::folder::storage(cx).is_some_and(|s| s.git_photos_hidden)
}

/// The photo to draw for `email`.
pub(crate) fn photo_of(email: &str, cx: &App) -> Option<Arc<Path>> {
    let photos = cx.try_global::<Photos>()?;
    let photo = photos.faces.get(&email.trim().to_lowercase())?;
    (!hidden(cx)).then(|| photo.clone())
}

impl Workbench {
    /// Looks for the photos of `people` (an address and, when known, a commit) that were not
    /// looked for yet. Who watches [`Photos`] is told when some are there.
    pub(crate) fn git_photos_want(
        &mut self,
        people: Vec<Want>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !cx.has_global::<Photos>() || hidden(cx) || !self.git_allowed() {
            return;
        }
        let Some(root) = self.scm.repository().map(|r| r.root().to_path_buf()) else {
            return;
        };
        let photos = cx.global_mut::<Photos>();
        for want in people {
            let email = want.email.trim().to_lowercase();
            if !email.is_empty() && photos.asked.insert((root.clone(), email)) {
                photos.waiting.push((root.clone(), want));
            }
        }
        self.git_photos_next(window, cx);
    }

    fn git_photos_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.scm.repository().map(|r| r.root().to_path_buf()) else {
            return;
        };
        let photos = cx.global_mut::<Photos>();
        if photos.running {
            return;
        }
        // Another window's repository looks for its own people.
        let mut wants = Vec::new();
        photos.waiting.retain(|(of, want)| {
            let mine = *of == root && wants.len() < ROUND;
            if mine {
                wants.push(want.clone());
            }
            !mine
        });
        if wants.is_empty() {
            return;
        }
        photos.running = true;
        let source = photos.source.clone();
        let repo = self.scm.repository().cloned();
        let task = cx
            .background_executor()
            .spawn(async move { repo.map_or_else(Vec::new, |repo| source(&repo, &wants)) });
        cx.spawn_in(window, async move |this, cx| {
            let found = task.await;
            // The global outlives this window: it must not stay "running" with it.
            nv_widgets::busy::update_app_when_free(cx, |cx| {
                cx.update_global::<Photos, _>(|photos, _| {
                    photos.running = false;
                    let found = found.into_iter().map(|(who, at)| (who, Arc::from(at)));
                    photos.faces.extend(found);
                })
            })
            .await;
            crate::documents::update_workbench(&this, cx, |wb, window, cx| {
                wb.git_photos_next(window, cx)
            })
            .await;
        })
        .detach();
    }

    pub(crate) fn git_toggle_photos(&mut self, cx: &mut Context<Self>) {
        let hide = !hidden(cx);
        crate::folder::update_storage(cx, |s| s.git_photos_hidden = hide);
        cx.refresh_windows();
    }
}

pub(crate) fn register_photo_commands(reg: &mut nv_command::Registry<crate::globals::AppHandler>) {
    crate::commands::register_on_workbench(
        reg,
        "notvscode.git.togglePhotos",
        "Toggle Profile Photos",
        Some("Git"),
        |wb, _, cx| wb.git_toggle_photos(cx),
    );
}
