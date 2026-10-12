//! The status bar's sync item and the Source Control view's publish / sync button, from the
//! git extension's `Bv` (status bar sync, `get command`, bundle offset 476692) and `Km`
//! (`getPublishBranchActionButton`, `getSyncChangesActionButton`, 434641), with the repository's
//! `syncLabel` / `syncTooltip` (557906). They are computed from the last refresh's branch and
//! remotes and memoised on the state they read, so a frame that changes nothing computes
//! nothing.
use crate::{git_remote::RemoteKind, workbench::Workbench};
use nv_scm::{BranchInfo, Remote};
use std::rc::Rc;

/// A local operation the sync item and the button wait for (git's `Checkout` and `Commit`);
/// `History` is the rest of the operations that show progress (stash, merge, rebase,
/// cherry-pick, tags, branch delete and rename, reset).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalOp {
    Checkout,
    Commit,
    History,
}

/// The status bar's sync item (`$(sync) 1↓ 2↑`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncItem {
    /// With `$(icon)` codes.
    pub text: String,
    pub tooltip: String,
    /// `None` while the item is plain text.
    pub command: Option<&'static str>,
    pub spinning: bool,
}

/// The Source Control view's publish or sync button (the commit button is drawn by the view
/// when this is `None`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionButton {
    /// With `$(icon)` codes: `$(sync) Sync Changes 1$(arrow-down) 2$(arrow-up)`.
    pub title: String,
    pub tooltip: String,
    pub command: &'static str,
    pub enabled: bool,
}

/// What the item reads.
pub struct SyncInputs<'a> {
    pub enabled: bool,
    pub branch: Option<&'a BranchInfo>,
    pub remotes: &'a [Remote],
    pub checkout: bool,
    pub commit: bool,
    pub syncing: bool,
}

/// What the button reads.
pub struct ButtonInputs<'a> {
    pub branch: Option<&'a BranchInfo>,
    pub remotes: &'a [Remote],
    pub has_changes_to_commit: bool,
    pub merge: bool,
    pub rebase: bool,
    pub checkout: bool,
    pub commit: bool,
    pub syncing: bool,
    pub publish: bool,
    pub sync: bool,
}

/// A branch with a name and a commit (`HEAD.name && HEAD.commit`).
fn named(branch: Option<&BranchInfo>) -> Option<&BranchInfo> {
    branch.filter(|b| b.name.is_some() && !b.commit.is_empty())
}

fn read_only(remotes: &[Remote], remote: &str) -> bool {
    remotes
        .iter()
        .find(|r| r.name == remote)
        .is_some_and(|r| r.is_read_only)
}

/// `syncLabel`: `{behind}↓ {ahead}↑`, `{behind}↓` for a read-only remote, `""` when in sync.
pub fn sync_label(branch: Option<&BranchInfo>, remotes: &[Remote]) -> String {
    let Some(b) = named(branch) else {
        return String::new();
    };
    let Some(up) = &b.upstream else {
        return String::new();
    };
    if up.ahead == 0 && up.behind == 0 {
        return String::new();
    }
    if read_only(remotes, &up.remote) {
        format!("{}\u{2193}", up.behind)
    } else {
        format!("{}\u{2193} {}\u{2191}", up.behind, up.ahead)
    }
}

/// `syncTooltip`.
pub fn sync_tooltip(branch: Option<&BranchInfo>, remotes: &[Remote]) -> String {
    let in_sync = || "Synchronize Changes".to_string();
    let Some(b) = named(branch) else {
        return in_sync();
    };
    let Some(up) = &b.upstream else {
        return in_sync();
    };
    if up.ahead == 0 && up.behind == 0 {
        return in_sync();
    }
    if read_only(remotes, &up.remote) || up.ahead == 0 {
        format!("Pull {} commits from {}/{}", up.behind, up.remote, up.name)
    } else if up.behind > 0 {
        format!(
            "Pull {} and push {} commits between {}/{}",
            up.behind, up.ahead, up.remote, up.name
        )
    } else {
        format!("Push {} commits to {}/{}", up.ahead, up.remote, up.name)
    }
}

/// The item (`Bv.command`): none without the setting or without remotes (no publisher is
/// registered, so the extension returns nothing then).
pub fn sync_item(i: &SyncInputs) -> Option<SyncItem> {
    if !i.enabled || i.remotes.is_empty() {
        return None;
    }
    let mut icon = "$(sync)";
    let mut label = String::new();
    let (mut command, mut tooltip): (Option<&'static str>, String) = (None, String::new());
    match named(i.branch) {
        Some(b) if b.upstream.is_some() => {
            label = sync_label(i.branch, i.remotes);
            command = Some("git.sync");
            tooltip = sync_tooltip(i.branch, i.remotes);
        }
        Some(_) => {
            icon = "$(cloud-upload)";
            command = Some("git.publish");
            tooltip = "Publish Branch".into();
        }
        None => {}
    }
    if i.checkout {
        command = None;
        tooltip = "Checking Out Changes...".into();
    }
    if i.commit {
        command = None;
        tooltip = "Committing Changes...".into();
    }
    let mut spinning = false;
    if i.syncing {
        icon = "$(sync~spin)";
        spinning = true;
        command = None;
        tooltip = "Synchronizing Changes...".into();
    }
    let text = if label.is_empty() {
        icon.to_string()
    } else {
        format!("{icon} {label}")
    };
    Some(SyncItem {
        text,
        tooltip,
        command,
        spinning,
    })
}

/// The publish or sync button (`getPublishBranchActionButton` ?? `getSyncChangesActionButton`),
/// for a repository with nothing to commit; `None` leaves the commit button.
pub fn action_button(i: &ButtonInputs) -> Option<ActionButton> {
    let b = i.branch?;
    if i.has_changes_to_commit {
        return None;
    }
    let busy = i.commit || i.merge || i.rebase;
    let enabled = !i.checkout && !i.syncing;
    if let Some(name) = &b.name
        && b.upstream.is_none()
    {
        if busy || !i.publish {
            return None;
        }
        let icon = if i.syncing {
            "$(sync~spin)"
        } else {
            "$(cloud-upload)"
        };
        return Some(ActionButton {
            title: format!("{icon} Publish Branch"),
            tooltip: if i.syncing {
                format!("Publishing Branch \"{name}\"...")
            } else {
                format!("Publish Branch \"{name}\"")
            },
            command: "git.publish",
            enabled,
        });
    }
    let up = b.upstream.as_ref()?;
    if (up.ahead == 0 && up.behind == 0) || busy || !i.sync {
        return None;
    }
    let ahead = if up.ahead > 0 {
        format!(" {}$(arrow-up)", up.ahead)
    } else {
        String::new()
    };
    let behind = if up.behind > 0 {
        format!(" {}$(arrow-down)", up.behind)
    } else {
        String::new()
    };
    let icon = if i.syncing { "$(sync~spin)" } else { "$(sync)" };
    Some(ActionButton {
        title: format!("{icon} Sync Changes{behind}{ahead}"),
        tooltip: if i.syncing {
            "Synchronizing Changes...".into()
        } else {
            sync_tooltip(i.branch, i.remotes)
        },
        command: "git.sync",
        enabled,
    })
}

/// What the last computation was made from; the item and the button are recomputed only when
/// it changes.
#[derive(Default)]
pub(crate) struct SyncCache {
    key: Option<(u64, u64, u8)>,
    item: Option<Rc<SyncItem>>,
    button: Option<ActionButton>,
    commit_shown: bool,
    /// How often the item and the button were computed (a test reads it).
    pub computes: u32,
}

impl Workbench {
    fn sync_ops(&self) -> (bool, bool, bool) {
        let local = self.scm.local_op;
        let syncing = self.scm.remote_op.as_ref().is_some_and(|op| {
            matches!(
                op.kind,
                RemoteKind::Sync | RemoteKind::Push | RemoteKind::Pull | RemoteKind::Publish
            )
        });
        (
            local == Some(LocalOp::Checkout),
            local == Some(LocalOp::Commit),
            syncing,
        )
    }

    fn refresh_sync_cache(&self) {
        let (checkout, commit, syncing) = self.sync_ops();
        let ops = u8::from(checkout) | u8::from(commit) << 1 | u8::from(syncing) << 2;
        let key = (self.scm.stamp(), self.settings.revision(), ops);
        let mut cache = self.scm.sync.borrow_mut();
        if cache.key == Some(key) {
            return;
        }
        cache.key = Some(key);
        cache.computes += 1;
        let settings = self.git_settings();
        cache.commit_shown = settings.show_action_button.commit;
        let enabled = self
            .settings
            .value("git.enableStatusBarSync")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let branch = self.scm.branch.as_ref();
        cache.item = sync_item(&SyncInputs {
            enabled: enabled && self.scm.repository().is_some(),
            branch,
            remotes: &self.scm.remotes,
            checkout,
            commit,
            syncing,
        })
        .map(Rc::new);
        let state = self.scm.state();
        cache.button = action_button(&ButtonInputs {
            branch,
            remotes: &self.scm.remotes,
            has_changes_to_commit: state.is_some_and(|s| s.has_changes_to_commit()),
            merge: state.is_some_and(|s| s.merge_in_progress),
            rebase: state.is_some_and(|s| s.rebase_in_progress),
            checkout,
            commit,
            syncing,
            publish: settings.show_action_button.publish,
            sync: settings.show_action_button.sync,
        });
    }

    /// The status bar's sync item.
    pub fn scm_sync_item(&self) -> Option<Rc<SyncItem>> {
        self.refresh_sync_cache();
        self.scm.sync.borrow().item.clone()
    }

    /// The publish or sync button of the Source Control view; `None` shows the commit button.
    pub fn scm_action_button(&self) -> Option<ActionButton> {
        self.refresh_sync_cache();
        self.scm.sync.borrow().button.clone()
    }

    /// How often the item and the button were computed (a frame that changes nothing adds none).
    pub fn scm_sync_computes(&self) -> u32 {
        self.scm.sync.borrow().computes
    }

    /// Whether the commit button shows (`git.showActionButton.commit`).
    pub(crate) fn scm_commit_button_shown(&self) -> bool {
        self.refresh_sync_cache();
        self.scm.sync.borrow().commit_shown
    }
}
