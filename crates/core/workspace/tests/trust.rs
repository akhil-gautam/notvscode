//! The Workspace Trust store: longest-prefix matching, the empty window, the parent-folder
//! rules and the lenient, fail-closed (de)serialisation.
use nv_workspace::{Storage, TrustStore, WorkspaceId, trust::normalize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn p(s: &str) -> PathBuf {
    PathBuf::from(s)
}

fn empty(id: &str) -> WorkspaceId {
    WorkspaceId::EmptyWindow(id.to_string())
}

fn folder(path: &str) -> WorkspaceId {
    WorkspaceId::Folder(p(path))
}

fn store(paths: &[&str]) -> TrustStore {
    let mut s = TrustStore::default();
    s.set_paths_trust(&paths.iter().map(|x| p(x)).collect::<Vec<_>>(), true);
    s
}

#[test]
fn the_longest_matching_entry_decides() {
    let s = store(&["/w", "/w/a/b"]);
    assert_eq!(s.matching_entry(&p("/w/a/b/c")), Some(Path::new("/w/a/b")));
    assert_eq!(s.matching_entry(&p("/w/x")), Some(Path::new("/w")));
    assert_eq!(s.matching_entry(&p("/other")), None);
    assert_eq!(s.matching_entry(&p("relative/path")), None);
}

#[test]
fn sibling_and_parent_of_a_trusted_folder_are_not_trusted() {
    let s = store(&["/w/a"]);
    assert!(s.is_path_trusted(&p("/w/a")));
    assert!(s.is_path_trusted(&p("/w/a/deep/f.rs")));
    for no in ["/w/ab", "/w", "/w/b", "/W/a"] {
        assert!(!s.is_path_trusted(&p(no)), "{no} must not be trusted");
    }
}

#[test]
fn dotdot_cannot_climb_out_of_a_trusted_folder() {
    let s = store(&["/w"]);
    assert!(!s.is_path_trusted(&p("/w/../etc")));
    assert!(s.is_path_trusted(&p("/w/a/../b")));
    assert_eq!(normalize(&p("/w/a/../../..")), Some(p("/")));
    assert_eq!(normalize(&p("w/a")), None);
    assert_eq!(normalize(&p("/w/./a/")), Some(p("/w/a")));
}

#[test]
fn a_folder_trusted_only_through_its_parent_cannot_be_distrusted_alone() {
    let mut s = store(&["/w"]);
    assert!(!s.can_set_workspace_trust(&[p("/w/a")], None));
    assert!(s.can_set_workspace_trust(&[p("/w")], None));
    assert!(!s.can_set_workspace_trust(&[p("/w")], Some(true)));
    assert!(!s.can_set_workspace_trust(&[p("/w")], Some(false)));
    s.set_workspace_trust(&folder("/w"), false);
    assert!(!s.is_path_trusted(&p("/w/a")));
    // Untrusted: always settable.
    assert!(s.can_set_workspace_trust(&[p("/w/a")], None));
}

#[test]
fn an_own_entry_under_a_trusted_parent_cannot_be_distrusted_either() {
    // The bundle's `canSetWorkspaceTrust` also refuses when the parent folder is trusted.
    let s = store(&["/w", "/w/a"]);
    assert!(!s.can_set_workspace_trust(&[p("/w/a")], None));
}

#[test]
fn a_multi_folder_workspace_is_trusted_only_if_every_folder_is() {
    let mut s = store(&["/a"]);
    assert_eq!(s.is_workspace_trusted(&[p("/a"), p("/b")]), Some(false));
    s.set_paths_trust(&[p("/b")], true);
    assert_eq!(s.is_workspace_trusted(&[p("/a"), p("/b")]), Some(true));
    assert_eq!(s.is_workspace_trusted(&[]), None);
    // Settable only when every folder has an entry of its own.
    assert!(s.can_set_workspace_trust(&[p("/a"), p("/b")], None));
    assert!(!s.can_set_workspace_trust(&[p("/a"), p("/a/x")], None));
}

#[test]
fn the_empty_window_uses_the_stored_value_then_the_startup_files_then_the_setting() {
    let cases: [(Option<bool>, Option<bool>, bool, bool); 4] = [
        (Some(false), Some(true), true, false),
        (None, Some(false), true, false),
        (None, None, true, true),
        (None, None, false, false),
    ];
    for (stored, files, setting, expected) in cases {
        let mut s = TrustStore::default();
        if let Some(stored) = stored {
            s.set_workspace_trust(&empty("w1"), stored);
        }
        assert_eq!(
            s.empty_window_trusted(Some("w1"), files, setting),
            expected,
            "{stored:?} {files:?} {setting}"
        );
        // A window without an id has no stored decision.
        assert_eq!(
            s.empty_window_trusted(None, files, setting),
            files.unwrap_or(setting)
        );
    }
}

#[test]
fn the_empty_window_decision_is_stored_by_set_workspace_trust() {
    let mut s = TrustStore::default();
    assert!(s.can_set_workspace_trust(&[], None));
    s.set_workspace_trust(&empty("w1"), false);
    assert_eq!(s.stored_empty_window_trust("w1"), Some(false));
    s.set_workspace_trust(&empty("w1"), true);
    assert_eq!(s.stored_empty_window_trust("w1"), Some(true));
}

// P7C-FWB-1 (I3): the `workspaceTrust` memento is per workspace (WB 4449519, WORKSPACE scope).

#[test]
fn each_empty_window_keeps_its_own_decision() {
    let mut s = TrustStore::default();
    s.set_workspace_trust(&empty("w1"), false);
    assert_eq!(s.stored_empty_window_trust("w1"), Some(false));
    assert_eq!(
        s.stored_empty_window_trust("w2"),
        None,
        "another window's decision"
    );
    assert!(s.empty_window_trusted(Some("w2"), None, true));
}

#[test]
fn accepting_out_of_workspace_files_is_per_workspace() {
    let mut s = store(&["/w"]);
    s.set_accepts_out_of_workspace_files(&folder("/w/a"), true);
    assert!(s.accepts_out_of_workspace_files(&folder("/w/a")));
    assert!(!s.accepts_out_of_workspace_files(&folder("/w/b")));
    assert!(!s.accepts_out_of_workspace_files(&empty("w1")));
    // A folder is one workspace however its path is spelled.
    assert!(s.accepts_out_of_workspace_files(&folder("/w/a/")));
    // Becoming untrusted resets that workspace's flag only.
    s.set_accepts_out_of_workspace_files(&folder("/w/b"), true);
    s.set_paths_trust(&[p("/w/a"), p("/w/b")], true);
    s.set_workspace_trust(&folder("/w/b"), false);
    assert!(s.accepts_out_of_workspace_files(&folder("/w/a")));
}

#[test]
fn the_global_values_of_earlier_versions_read_as_unset() {
    let v = json!({
        "uriTrustInfo": [],
        "acceptsOutOfWorkspaceFiles": true,
        "isEmptyWorkspaceTrusted": false,
    });
    let s: TrustStore = serde_json::from_value(v).unwrap();
    assert!(!s.accepts_out_of_workspace_files(&folder("/w")));
    assert_eq!(s.stored_empty_window_trust("w1"), None);
    let out = serde_json::to_value(&s).unwrap();
    assert!(out.get("acceptsOutOfWorkspaceFiles").is_none(), "{out}");
    assert!(out.get("isEmptyWorkspaceTrusted").is_none(), "{out}");
}

#[test]
fn the_mementos_round_trip_and_bad_entries_are_dropped() {
    let mut s = TrustStore::default();
    s.set_accepts_out_of_workspace_files(&folder("/w"), true);
    s.set_workspace_trust(&empty("w1"), false);
    s.set_workspace_trust(&empty("w2"), true);
    s.set_accepts_out_of_workspace_files(&empty("w2"), true);
    let back: TrustStore = serde_json::from_value(serde_json::to_value(&s).unwrap()).unwrap();
    assert_eq!(back, s);
    let v = json!({"workspaces": [
        {"folder": "rel", "acceptsOutOfWorkspaceFiles": true},
        {"emptyWindow": "", "isEmptyWorkspaceTrusted": true},
        {"folder": "/a", "emptyWindow": "x", "acceptsOutOfWorkspaceFiles": true},
        {"emptyWindow": 4},
        "junk",
        {"folder": "/b/", "acceptsOutOfWorkspaceFiles": "yes"},
        {"emptyWindow": "w3", "isEmptyWorkspaceTrusted": true},
    ]});
    let s: TrustStore = serde_json::from_value(v).unwrap();
    assert!(!s.accepts_out_of_workspace_files(&folder("/a")));
    assert!(!s.accepts_out_of_workspace_files(&folder("/b")));
    assert_eq!(s.stored_empty_window_trust("x"), None);
    assert_eq!(s.stored_empty_window_trust("w3"), Some(true));
}

#[test]
fn retaining_workspaces_drops_the_others_mementos() {
    let mut s = TrustStore::default();
    s.set_accepts_out_of_workspace_files(&folder("/gone"), true);
    s.set_accepts_out_of_workspace_files(&folder("/kept"), true);
    s.set_workspace_trust(&empty("old"), true);
    s.set_workspace_trust(&empty("live"), false);
    s.retain_workspaces(|ws| *ws == folder("/kept") || *ws == empty("live"));
    assert!(!s.accepts_out_of_workspace_files(&folder("/gone")));
    assert!(s.accepts_out_of_workspace_files(&folder("/kept")));
    assert_eq!(s.stored_empty_window_trust("old"), None);
    assert_eq!(s.stored_empty_window_trust("live"), Some(false));
}

#[test]
fn parent_folder_trust_trusts_the_parent_directory() {
    assert!(TrustStore::can_set_parent_folder_trust(&p("/w/a")));
    assert!(!TrustStore::can_set_parent_folder_trust(&p("/")));
    assert!(!TrustStore::can_set_parent_folder_trust(&p("relative")));
    let mut s = TrustStore::default();
    s.set_parent_folder_trust(&p("/w/a"));
    assert!(s.is_path_trusted(&p("/w/b")));
    assert_eq!(s.trusted_paths(), [p("/w")]);
    s.set_parent_folder_trust(&p("/"));
    assert_eq!(
        s.trusted_paths(),
        [p("/w")],
        "a root has no parent to trust"
    );
}

#[test]
fn becoming_untrusted_resets_accepts_out_of_workspace_files() {
    let mut s = store(&["/w"]);
    s.set_accepts_out_of_workspace_files(&folder("/w"), true);
    s.set_workspace_trust(&folder("/w"), false);
    assert!(!s.accepts_out_of_workspace_files(&folder("/w")));

    // A parent entry keeps the folder trusted: the flag is left alone.
    let mut s = store(&["/w", "/w/a"]);
    s.set_accepts_out_of_workspace_files(&folder("/w/a"), true);
    s.set_workspace_trust(&folder("/w/a"), false);
    assert!(s.is_path_trusted(&p("/w/a")));
    assert!(s.accepts_out_of_workspace_files(&folder("/w/a")));

    // An empty window restricted by the user resets its own.
    let mut s = TrustStore::default();
    s.set_accepts_out_of_workspace_files(&empty("w1"), true);
    s.set_workspace_trust(&empty("w1"), false);
    assert!(!s.accepts_out_of_workspace_files(&empty("w1")));
}

#[test]
fn entries_that_are_not_trusted_true_are_dropped_on_load() {
    let v = json!({"uriTrustInfo": [
        {"uri": "/a", "trusted": false},
        {"uri": "rel/p", "trusted": true},
        {"uri": "/b/", "trusted": true},
        {"uri": 7, "trusted": true},
        "junk",
        {"trusted": true},
        {"uri": "/c", "trusted": "true"},
    ]});
    let s: TrustStore = serde_json::from_value(v).unwrap();
    assert_eq!(s.trusted_paths(), [p("/b")]);
}

#[test]
fn set_trusted_paths_dedupes_and_strips_trailing_separators() {
    let mut s = TrustStore::default();
    s.set_trusted_paths(vec![p("/a/"), p("/a"), p("/b//"), p("relative")]);
    assert_eq!(s.trusted_paths(), [p("/a"), p("/b")]);
}

#[test]
fn a_mistyped_trust_field_does_not_reject_the_rest_of_storage() {
    for text in [
        r#"{"recentFolders":["/r"],"workspaceTrust":"yes"}"#,
        r#"{"recentFolders":["/r"],"workspaceTrust":{"uriTrustInfo":5}}"#,
        r#"{"recentFolders":["/r"],"workspaceTrust":{"uriTrustInfo":[{"uri":"/a","trusted":true}],"acceptsOutOfWorkspaceFiles":"x","isEmptyWorkspaceTrusted":3}}"#,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("storage.json");
        std::fs::write(&path, text).unwrap();
        let s = Storage::load(&path);
        assert_eq!(s.recent_folders, [p("/r")], "{text}");
        assert!(
            !s.workspace_trust
                .accepts_out_of_workspace_files(&folder("/a"))
        );
        assert_eq!(s.workspace_trust.stored_empty_window_trust("w1"), None);
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("storage.json");
    std::fs::write(&path, r#"{"recentFolders":["/r"],"workspaceTrust":"yes"}"#).unwrap();
    assert!(
        Storage::load(&path)
            .workspace_trust
            .trusted_paths()
            .is_empty()
    );
}

#[test]
fn mistyped_workspace_flags_do_not_reject_the_rest_of_storage() {
    for text in [
        r#"{"recentFolders":["/r"],"workspaceFlags":[1]}"#,
        r#"{"recentFolders":["/r"],"workspaceFlags":{"/w":"x","rel":{"trustPromptShown":true}}}"#,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("storage.json");
        std::fs::write(&path, text).unwrap();
        let s = Storage::load(&path);
        assert_eq!(s.recent_folders, [p("/r")], "{text}");
        assert!(!s.flags(Path::new("/w")).trust_prompt_shown);
        assert!(!s.flags(Path::new("rel")).trust_prompt_shown);
    }
}

#[test]
fn storage_round_trips_the_trust_store_and_the_flags() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sub/storage.json");
    let mut s = Storage::default();
    s.workspace_trust
        .set_paths_trust(&[p("/w"), p("/x/y")], true);
    s.workspace_trust
        .set_accepts_out_of_workspace_files(&folder("/w"), true);
    s.workspace_trust.set_workspace_trust(&empty("w1"), false);
    s.flags_mut(Path::new("/w")).trust_prompt_shown = true;
    s.flags_mut(Path::new("/w")).restricted_banner_dismissed = true;
    s.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"uriTrustInfo\""));
    assert!(text.contains("\"acceptsOutOfWorkspaceFiles\""));
    assert_eq!(Storage::load(&path), s);

    // A workspace whose memento is unset has no entry.
    let mut unset = Storage::default();
    unset.workspace_trust.set_paths_trust(&[p("/w")], true);
    let json: Value = serde_json::from_str(&unset.to_json().unwrap()).unwrap();
    assert_eq!(json["workspaceTrust"]["workspaces"], json!([]));
}

#[test]
fn any_json_value_deserialises_without_panicking() {
    let values = [
        Value::Null,
        json!(true),
        json!(1),
        json!(1.5),
        json!("s"),
        json!([]),
        json!({}),
        json!([[[[]]]]),
        json!({"uriTrustInfo": {"uriTrustInfo": [[{"uri": []}]]}}),
        json!({"uriTrustInfo": [null, [], {"uri": null, "trusted": null}]}),
        json!({"acceptsOutOfWorkspaceFiles": {"a": 1}, "isEmptyWorkspaceTrusted": []}),
    ];
    for v in values {
        let s: TrustStore = serde_json::from_value(v).unwrap();
        assert!(s.trusted_paths().is_empty());
    }
}
