//! The Workspace Trust store: longest-prefix matching, the empty window, the parent-folder
//! rules and the lenient, fail-closed (de)serialisation.
use nv_workspace::{Storage, TrustStore, trust::normalize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn p(s: &str) -> PathBuf {
    PathBuf::from(s)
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
    s.set_workspace_trust(&[p("/w")], false);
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
        s.is_empty_workspace_trusted = stored;
        assert_eq!(
            s.empty_window_trusted(files, setting),
            expected,
            "{stored:?} {files:?} {setting}"
        );
    }
}

#[test]
fn the_empty_window_decision_is_stored_by_set_workspace_trust() {
    let mut s = TrustStore::default();
    assert!(s.can_set_workspace_trust(&[], None));
    s.set_workspace_trust(&[], false);
    assert_eq!(s.is_empty_workspace_trusted, Some(false));
    s.set_workspace_trust(&[], true);
    assert_eq!(s.is_empty_workspace_trusted, Some(true));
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
    s.accepts_out_of_workspace_files = true;
    s.set_workspace_trust(&[p("/w")], false);
    assert!(!s.accepts_out_of_workspace_files);

    // A parent entry keeps the folder trusted: the flag is left alone.
    let mut s = store(&["/w", "/w/a"]);
    s.accepts_out_of_workspace_files = true;
    s.set_workspace_trust(&[p("/w/a")], false);
    assert!(s.is_path_trusted(&p("/w/a")));
    assert!(s.accepts_out_of_workspace_files);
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
        assert!(!s.workspace_trust.accepts_out_of_workspace_files);
        assert_eq!(s.workspace_trust.is_empty_workspace_trusted, None);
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
    s.workspace_trust.accepts_out_of_workspace_files = true;
    s.workspace_trust.is_empty_workspace_trusted = Some(false);
    s.flags_mut(Path::new("/w")).trust_prompt_shown = true;
    s.flags_mut(Path::new("/w")).restricted_banner_dismissed = true;
    s.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"uriTrustInfo\""));
    assert!(text.contains("\"acceptsOutOfWorkspaceFiles\""));
    assert_eq!(Storage::load(&path), s);

    // `isEmptyWorkspaceTrusted` is omitted while unset.
    let mut unset = Storage::default();
    unset.workspace_trust.set_paths_trust(&[p("/w")], true);
    let json: Value = serde_json::from_str(&unset.to_json().unwrap()).unwrap();
    assert!(
        json["workspaceTrust"]
            .get("isEmptyWorkspaceTrusted")
            .is_none()
    );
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
