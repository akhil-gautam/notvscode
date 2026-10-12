use nv_lsp::dynamic::{MAX_REGISTRATIONS, Registrations};
use nv_lsp::lsp::{self, Registration};
use nv_lsp::path_to_uri;
use serde_json::{Value, json};
use std::path::Path;

fn reg(id: &str, method: &str, options: Value) -> Registration {
    Registration {
        id: id.into(),
        method: method.into(),
        register_options: Some(options),
    }
}

fn uri(path: &str) -> lsp::Uri {
    path_to_uri(Path::new(path))
}

#[test]
fn register_then_has_matches_language_scheme_and_pattern() {
    let mut r = Registrations::default();
    r.register(vec![
        reg(
            "a",
            "textDocument/declaration",
            json!({"documentSelector": [{"language": "rust"}]}),
        ),
        reg(
            "b",
            "textDocument/typeDefinition",
            json!({"documentSelector": [{"scheme": "file", "pattern": "**/*.toml"}]}),
        ),
        // No selector: every document.
        reg("c", "textDocument/rename", json!({})),
        reg(
            "d",
            "textDocument/hover",
            json!({"documentSelector": [{"language": "go"}, {"pattern": "**/src/**/*.go"}]}),
        ),
    ]);
    let rs = uri("/ws/a.rs");
    let toml = uri("/ws/Cargo.toml");
    assert!(r.has("textDocument/declaration", &rs, "rust"));
    assert!(!r.has("textDocument/declaration", &rs, "go"));
    assert!(r.has("textDocument/typeDefinition", &toml, "toml"));
    assert!(!r.has("textDocument/typeDefinition", &rs, "rust"));
    assert!(r.has("textDocument/rename", &rs, "anything"));
    // Either filter selects; the glob also sees the path under a folder.
    assert!(r.has("textDocument/hover", &uri("/x/src/a/b.go"), "text"));
    assert!(r.has("textDocument/hover", &rs, "go"));
    assert!(!r.has("textDocument/hover", &rs, "rust"));
    // A method nobody registered, and a scheme that is not the file's.
    assert!(!r.has("textDocument/references", &rs, "rust"));
    let untitled: lsp::Uri = "untitled:Untitled-1".parse().unwrap();
    assert!(!r.has("textDocument/typeDefinition", &untitled, "toml"));
    assert_eq!(
        r.options("textDocument/rename", &rs, "rust"),
        Some(&json!({}))
    );
}

#[test]
fn unregister_removes_by_id() {
    let mut r = Registrations::default();
    r.register(vec![
        reg("a", "textDocument/declaration", json!({})),
        reg("b", "textDocument/typeDefinition", json!({})),
    ]);
    let u = uri("/ws/a.rs");
    r.unregister(&["a".into(), "nope".into()]);
    assert!(!r.has("textDocument/declaration", &u, "rust"));
    assert!(r.has("textDocument/typeDefinition", &u, "rust"));
    assert_eq!(r.len(), 1);
}

#[test]
fn a_malformed_registration_is_skipped_not_fatal() {
    let mut r = Registrations::default();
    r.register(vec![
        reg("", "textDocument/declaration", json!({})),
        reg("x", "", json!({})),
        // The selector is not a list of filters; the watchers are not watchers.
        reg("y", "textDocument/rename", json!({"documentSelector": 5})),
        reg(
            "z",
            "workspace/didChangeWatchedFiles",
            json!({"watchers": "no"}),
        ),
        reg("ok", "textDocument/typeDefinition", json!({})),
    ]);
    assert_eq!(r.len(), 1);
    assert!(r.has("textDocument/typeDefinition", &uri("/a"), "x"));
    // A filter with no field selects nothing.
    r.register(vec![reg(
        "empty",
        "textDocument/hover",
        json!({"documentSelector": [{}]}),
    )]);
    assert!(!r.has("textDocument/hover", &uri("/a"), "x"));
}

#[test]
fn registering_the_same_id_twice_replaces() {
    let mut r = Registrations::default();
    r.register(vec![reg(
        "a",
        "textDocument/declaration",
        json!({"documentSelector": [{"language": "rust"}]}),
    )]);
    let before = r.generation();
    r.register(vec![reg(
        "a",
        "textDocument/declaration",
        json!({"documentSelector": [{"language": "go"}]}),
    )]);
    assert_eq!(r.len(), 1);
    assert!(r.generation() > before);
    let u = uri("/a.go");
    assert!(r.has("textDocument/declaration", &u, "go"));
    assert!(!r.has("textDocument/declaration", &u, "rust"));
}

#[test]
fn watchers_are_collected_from_didchangewatchedfiles_registrations() {
    let mut r = Registrations::default();
    r.register(vec![
        reg(
            "w1",
            "workspace/didChangeWatchedFiles",
            json!({"watchers": [{"globPattern": "**/*.rs"}, {"globPattern": "**/Cargo.toml", "kind": 2}]}),
        ),
        reg(
            "w2",
            "workspace/didChangeWatchedFiles",
            json!({"watchers": [{"globPattern": {"baseUri": "file:///ws", "pattern": "src/**"}}]}),
        ),
        reg("other", "textDocument/rename", json!({})),
    ]);
    assert_eq!(r.watchers().len(), 3);
    r.unregister(&["w1".into()]);
    assert_eq!(r.watchers().len(), 1);
}

#[test]
fn registrations_are_bounded_and_clear_frees_them() {
    let mut r = Registrations::default();
    r.register(
        (0..MAX_REGISTRATIONS + 50)
            .map(|i| reg(&format!("r{i}"), "textDocument/rename", json!({})))
            .collect(),
    );
    assert_eq!(r.len(), MAX_REGISTRATIONS);
    // An id that is already there still replaces at the limit.
    r.register(vec![reg("r0", "textDocument/hover", json!({}))]);
    assert!(r.has("textDocument/hover", &uri("/a"), "x"));
    r.clear();
    assert!(r.is_empty());
    assert!(r.watchers().is_empty());
}

#[test]
fn a_star_language_or_scheme_matches_any() {
    let mut r = Registrations::default();
    r.register(vec![
        reg(
            "a",
            "textDocument/hover",
            json!({"documentSelector": [{"scheme": "file", "language": "*"}]}),
        ),
        reg(
            "b",
            "textDocument/rename",
            json!({"documentSelector": [{"scheme": "*", "language": "rust"}]}),
        ),
    ]);
    let rs = uri("/ws/a.rs");
    let untitled: lsp::Uri = "untitled:Untitled-1".parse().unwrap();
    assert!(r.has("textDocument/hover", &rs, "anything"));
    assert!(!r.has("textDocument/hover", &untitled, "anything"));
    assert!(r.has("textDocument/rename", &rs, "rust"));
    assert!(r.has("textDocument/rename", &untitled, "rust"));
    assert!(!r.has("textDocument/rename", &rs, "go"));
}

#[test]
fn selector_globs_compile_once_when_registered_not_per_lookup() {
    let mut r = Registrations::default();
    r.register(vec![
        reg(
            "b",
            "textDocument/hover",
            json!({"documentSelector": [{"pattern": "**/*.go"}, {"pattern": "**/*.rs"}]}),
        ),
        reg(
            "a",
            "textDocument/hover",
            json!({"documentSelector": [{"pattern": "**/*.rs"}], "tag": "first by id"}),
        ),
    ]);
    assert_eq!(r.compiled_patterns(), 3);
    let rs = uri("/ws/a.rs");
    for _ in 0..50 {
        assert!(r.has("textDocument/hover", &rs, "rust"));
    }
    assert_eq!(r.compiled_patterns(), 3, "lookups compile nothing");
    // The first registration by id answers `options`.
    assert_eq!(
        r.options("textDocument/hover", &rs, "rust")
            .and_then(|o| o.get("tag")),
        Some(&json!("first by id"))
    );
}
