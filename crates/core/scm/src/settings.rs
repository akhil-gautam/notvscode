//! The `git.*` settings the remote operations read (`extensions/git/package.json`), with
//! VS Code's defaults. A value of the wrong type falls back to its default.
use std::collections::BTreeMap;

/// Where the values come from: the app's settings, or a map in a test.
pub trait SettingSource {
    fn bool(&self, key: &str) -> Option<bool>;
    fn u64(&self, key: &str) -> Option<u64>;
    fn string(&self, key: &str) -> Option<String>;
    fn strings(&self, key: &str) -> Option<Vec<String>>;
    /// An object of booleans (`git.showActionButton`). Required, so that an adapter cannot
    /// silently drop the object and show every button.
    fn bool_map(&self, key: &str) -> Option<BTreeMap<String, bool>>;
}

/// `git.autofetch`: `false`, `true` or `"all"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Autofetch {
    Off,
    On,
    All,
}

/// `git.openAfterClone`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenAfterClone {
    Always,
    AlwaysNewWindow,
    WhenNoFolderOpen,
    Prompt,
}

/// `git.showActionButton`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionButtons {
    pub commit: bool,
    pub publish: bool,
    pub sync: bool,
}

/// `git.blame.*` and `git.commitShortHashLength`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlameSettings {
    pub status_bar_enabled: bool,
    pub status_bar_template: String,
    pub decoration_enabled: bool,
    pub decoration_template: String,
    pub decoration_disable_hover: bool,
    pub ignore_whitespace: bool,
    /// `git.commitShortHashLength`, 7 to 40.
    pub short_hash_length: usize,
}

impl BlameSettings {
    pub fn read(src: &dyn SettingSource) -> BlameSettings {
        let flag = |key: &str, default: bool| src.bool(key).unwrap_or(default);
        BlameSettings {
            status_bar_enabled: flag("git.blame.statusBarItem.enabled", true),
            status_bar_template: src
                .string("git.blame.statusBarItem.template")
                .unwrap_or_else(|| "${authorName} (${authorDateAgo})".into()),
            decoration_enabled: flag("git.blame.editorDecoration.enabled", false),
            decoration_template: src
                .string("git.blame.editorDecoration.template")
                .unwrap_or_else(|| "${subject}, ${authorName} (${authorDateAgo})".into()),
            decoration_disable_hover: flag("git.blame.editorDecoration.disableHover", false),
            ignore_whitespace: flag("git.blame.ignoreWhitespace", false),
            short_hash_length: src
                .u64("git.commitShortHashLength")
                .map_or(7, |n| n.clamp(7, 40) as usize),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GitSettings {
    pub autofetch: Autofetch,
    pub autofetch_period_secs: u64,
    pub auto_stash: bool,
    pub allow_force_push: bool,
    pub confirm_force_push: bool,
    pub confirm_sync: bool,
    pub fetch_on_pull: bool,
    pub follow_tags_when_sync: bool,
    pub prune_on_fetch: bool,
    pub pull_tags: bool,
    pub rebase_when_sync: bool,
    pub show_push_success_notification: bool,
    pub use_force_push_with_lease: bool,
    pub use_force_push_if_includes: bool,
    pub default_clone_directory: Option<String>,
    pub open_after_clone: OpenAfterClone,
    pub ignore_rebase_warning: bool,
    pub replace_tags_when_pull: bool,
    pub show_action_button: ActionButtons,
    pub commands_to_log: Vec<String>,
    /// `git.useIntegratedAskPass`: the empty askpass for every git process.
    pub use_integrated_ask_pass: bool,
    /// `git.useEditorAsCommitInput`: the empty editor for every git process.
    pub use_editor_as_commit_input: bool,
    /// `git.supportCancellation`: sync shows a notification with a Cancel button.
    pub support_cancellation: bool,
    /// `git.requireGitUserConfig`: commits run with `-c user.useConfigOnly=true`, so git
    /// refuses rather than guess an identity.
    pub require_git_user_config: bool,
    /// `git.discardUntrackedChangesToTrash` (default on): a discarded untracked file goes to
    /// the Trash; off, `git clean` deletes it for good and the question says so.
    pub discard_untracked_changes_to_trash: bool,
    pub blame: BlameSettings,
}

impl GitSettings {
    pub fn read(src: &dyn SettingSource) -> GitSettings {
        let flag = |key: &str, default: bool| src.bool(&format!("git.{key}")).unwrap_or(default);
        let autofetch = match (src.bool("git.autofetch"), src.string("git.autofetch")) {
            (Some(true), _) => Autofetch::On,
            (Some(false), _) => Autofetch::Off,
            (None, Some(s)) if s == "all" => Autofetch::All,
            _ => Autofetch::Off,
        };
        let open_after_clone = match src.string("git.openAfterClone").as_deref() {
            Some("always") => OpenAfterClone::Always,
            Some("alwaysNewWindow") => OpenAfterClone::AlwaysNewWindow,
            Some("whenNoFolderOpen") => OpenAfterClone::WhenNoFolderOpen,
            _ => OpenAfterClone::Prompt,
        };
        let buttons = src.bool_map("git.showActionButton").unwrap_or_default();
        let button = |name: &str| buttons.get(name).copied().unwrap_or(true);
        GitSettings {
            autofetch,
            autofetch_period_secs: src.u64("git.autofetchPeriod").unwrap_or(180),
            auto_stash: flag("autoStash", false),
            allow_force_push: flag("allowForcePush", false),
            confirm_force_push: flag("confirmForcePush", true),
            confirm_sync: flag("confirmSync", true),
            fetch_on_pull: flag("fetchOnPull", false),
            follow_tags_when_sync: flag("followTagsWhenSync", false),
            prune_on_fetch: flag("pruneOnFetch", false),
            pull_tags: flag("pullTags", true),
            rebase_when_sync: flag("rebaseWhenSync", false),
            show_push_success_notification: flag("showPushSuccessNotification", false),
            use_force_push_with_lease: flag("useForcePushWithLease", true),
            use_force_push_if_includes: flag("useForcePushIfIncludes", true),
            default_clone_directory: src.string("git.defaultCloneDirectory"),
            open_after_clone,
            ignore_rebase_warning: flag("ignoreRebaseWarning", false),
            replace_tags_when_pull: flag("replaceTagsWhenPull", false),
            show_action_button: ActionButtons {
                commit: button("commit"),
                publish: button("publish"),
                sync: button("sync"),
            },
            commands_to_log: src.strings("git.commandsToLog").unwrap_or_default(),
            use_integrated_ask_pass: flag("useIntegratedAskPass", true),
            use_editor_as_commit_input: flag("useEditorAsCommitInput", true),
            support_cancellation: flag("supportCancellation", false),
            require_git_user_config: flag("requireGitUserConfig", true),
            discard_untracked_changes_to_trash: flag("discardUntrackedChangesToTrash", true),
            blame: BlameSettings::read(src),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    struct Map {
        bools: HashMap<&'static str, bool>,
        nums: HashMap<&'static str, u64>,
        strs: HashMap<&'static str, String>,
        lists: HashMap<&'static str, Vec<String>>,
        objects: HashMap<&'static str, BTreeMap<String, bool>>,
    }

    impl SettingSource for Map {
        fn bool(&self, key: &str) -> Option<bool> {
            self.bools.get(key).copied()
        }
        fn u64(&self, key: &str) -> Option<u64> {
            self.nums.get(key).copied()
        }
        fn string(&self, key: &str) -> Option<String> {
            self.strs.get(key).cloned()
        }
        fn strings(&self, key: &str) -> Option<Vec<String>> {
            self.lists.get(key).cloned()
        }
        fn bool_map(&self, key: &str) -> Option<BTreeMap<String, bool>> {
            self.objects.get(key).cloned()
        }
    }

    #[test]
    fn defaults_are_vs_codes() {
        assert_eq!(
            GitSettings::read(&Map::default()),
            GitSettings {
                autofetch: Autofetch::Off,
                autofetch_period_secs: 180,
                auto_stash: false,
                allow_force_push: false,
                confirm_force_push: true,
                confirm_sync: true,
                fetch_on_pull: false,
                follow_tags_when_sync: false,
                prune_on_fetch: false,
                pull_tags: true,
                rebase_when_sync: false,
                show_push_success_notification: false,
                use_force_push_with_lease: true,
                use_force_push_if_includes: true,
                default_clone_directory: None,
                open_after_clone: OpenAfterClone::Prompt,
                ignore_rebase_warning: false,
                replace_tags_when_pull: false,
                show_action_button: ActionButtons {
                    commit: true,
                    publish: true,
                    sync: true
                },
                commands_to_log: vec![],
                use_integrated_ask_pass: true,
                use_editor_as_commit_input: true,
                support_cancellation: false,
                require_git_user_config: true,
                discard_untracked_changes_to_trash: true,
                blame: BlameSettings {
                    status_bar_enabled: true,
                    status_bar_template: "${authorName} (${authorDateAgo})".into(),
                    decoration_enabled: false,
                    decoration_template: "${subject}, ${authorName} (${authorDateAgo})".into(),
                    decoration_disable_hover: false,
                    ignore_whitespace: false,
                    short_hash_length: 7,
                },
            }
        );
    }

    #[test]
    fn values_override_and_wrong_types_fall_back() {
        let mut m = Map::default();
        m.strs.insert("git.autofetch", "all".into());
        m.strs.insert("git.openAfterClone", "bogus".into());
        m.strs.insert("git.defaultCloneDirectory", "/work".into());
        // A number where a boolean belongs is no boolean for the source: the default stays.
        m.nums.insert("git.pullTags", 3);
        m.bools.insert("git.confirmSync", false);
        m.bools.insert("git.rebaseWhenSync", true);
        m.bools.insert("git.useIntegratedAskPass", false);
        m.lists.insert("git.commandsToLog", vec!["push".into()]);
        m.objects.insert(
            "git.showActionButton",
            BTreeMap::from([("publish".to_string(), false)]),
        );
        let s = GitSettings::read(&m);
        assert_eq!(s.autofetch, Autofetch::All);
        assert_eq!(s.autofetch_period_secs, 180);
        assert_eq!(s.open_after_clone, OpenAfterClone::Prompt);
        assert_eq!(s.default_clone_directory.as_deref(), Some("/work"));
        assert!(s.pull_tags);
        assert!(!s.confirm_sync);
        assert!(s.rebase_when_sync);
        assert!(!s.use_integrated_ask_pass && s.use_editor_as_commit_input);
        assert_eq!(s.commands_to_log, ["push"]);
        assert!(s.show_action_button.commit && !s.show_action_button.publish);

        let mut m = Map::default();
        m.bools.insert("git.autofetch", true);
        assert_eq!(GitSettings::read(&m).autofetch, Autofetch::On);
        for (v, want) in [
            ("always", OpenAfterClone::Always),
            ("alwaysNewWindow", OpenAfterClone::AlwaysNewWindow),
            ("whenNoFolderOpen", OpenAfterClone::WhenNoFolderOpen),
        ] {
            let mut m = Map::default();
            m.strs.insert("git.openAfterClone", v.into());
            assert_eq!(GitSettings::read(&m).open_after_clone, want);
        }
        let mut m = Map::default();
        m.strs.insert("git.autofetch", "sometimes".into());
        assert_eq!(GitSettings::read(&m).autofetch, Autofetch::Off);
    }

    #[test]
    fn blame_settings_read_and_the_hash_length_is_clamped() {
        let mut m = Map::default();
        m.bools.insert("git.blame.editorDecoration.enabled", true);
        m.bools.insert("git.blame.statusBarItem.enabled", false);
        m.bools.insert("git.blame.ignoreWhitespace", true);
        m.strs
            .insert("git.blame.statusBarItem.template", "${hashShort}".into());
        m.nums.insert("git.commitShortHashLength", 3);
        let b = BlameSettings::read(&m);
        assert!(b.decoration_enabled && !b.status_bar_enabled && b.ignore_whitespace);
        assert_eq!(b.status_bar_template, "${hashShort}");
        assert_eq!(b.short_hash_length, 7);
        m.nums.insert("git.commitShortHashLength", 99);
        assert_eq!(BlameSettings::read(&m).short_hash_length, 40);
        assert_eq!(GitSettings::read(&m).blame.short_hash_length, 40);
    }
}
