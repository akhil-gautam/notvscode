//! The generated schema (`data/schema.json`) and its reader.
use nv_settings::schema::{self, SettingType};
use serde_json::json;
use std::collections::HashSet;

#[test]
fn the_schema_has_the_known_keys_with_the_bundle_values() {
    let restore = schema::get("window.restoreWindows").expect("window.restoreWindows");
    assert_eq!(restore.default, json!("all"));
    assert_eq!(
        restore.enum_values,
        ["preserve", "all", "folders", "one", "none"]
    );
    assert_eq!(restore.scope, 1);
    assert_eq!(restore.ty, SettingType::String);
    assert_eq!(restore.enum_descriptions.len(), 5);
    let hot_exit = schema::get("files.hotExit").unwrap();
    assert_eq!(
        hot_exit.enum_values,
        ["off", "onExit", "onExitAndWindowClose"]
    );
    assert_eq!(hot_exit.default, json!("onExit"));
    assert_eq!(hot_exit.scope, 1);
    let prompt = schema::get("security.workspace.trust.startupPrompt").unwrap();
    assert_eq!(prompt.default, json!("never"));
    assert!(schema::get("terminal.integrated.cwd").unwrap().restricted);
    let font = schema::get("editor.fontSize").unwrap();
    assert_eq!((font.minimum, font.maximum), (Some(6.0), Some(100.0)));
    assert_eq!(font.ty, SettingType::Number);
    assert_eq!(schema::get("editor.wordWrap").unwrap().scope, 6);
    assert!(schema::get("not.a.setting").is_none());
    assert!(schema::all().len() > 1500, "{}", schema::all().len());
}

#[test]
fn every_key_the_typed_readers_use_is_in_the_schema_and_implemented() {
    let sources = [
        include_str!("../src/typed.rs"),
        include_str!("../src/terminal.rs"),
        include_str!("../src/display_settings.rs"),
    ];
    let mut keys = HashSet::new();
    let setting_like = |part: &str| {
        let head = part.split('.').next().unwrap_or("");
        !head.is_empty()
            && head.chars().next().is_some_and(|c| c.is_ascii_lowercase())
            && head.chars().all(|c| c.is_ascii_alphanumeric())
            && part.contains('.')
            && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '.')
    };
    for source in [sources[0], sources[2]] {
        for part in source.split('"').skip(1).step_by(2) {
            if setting_like(part) {
                keys.insert(part.to_string());
            }
        }
    }
    // The terminal reader builds its keys with `key("cwd")` under `terminal.integrated.`.
    for part in sources[1].split("key(\"").skip(1) {
        let name = part.split('"').next().unwrap_or("");
        keys.insert(format!("terminal.integrated.{name}"));
    }
    assert!(keys.len() > 100, "{} keys scanned", keys.len());
    for key in keys {
        let spec = schema::get(&key).unwrap_or_else(|| panic!("{key} is not in the schema"));
        assert!(spec.implemented, "{key} is read but not in implemented.txt");
    }
}

#[test]
fn implemented_keys_all_have_defaults() {
    let defaults = nv_settings::Layer::defaults().to_value();
    let mut n = 0;
    for key in include_str!("../data/implemented.txt")
        .lines()
        .filter(|l| !l.starts_with("//") && !l.trim().is_empty())
    {
        let spec = schema::get(key).unwrap_or_else(|| panic!("{key} is not in the schema"));
        assert!(spec.implemented, "{key}");
        let mut node = &defaults["tree"];
        for part in key.split('.') {
            node = &node[part];
        }
        assert!(
            !node.is_null() || spec.default.is_null(),
            "{key} has no default"
        );
        n += 1;
    }
    assert!(n >= 148, "{n}");
    assert_eq!(schema::implemented().count(), n);
}

#[test]
fn descriptions_have_no_unresolved_nls_markers() {
    assert!(!schema::all().is_empty());
    for spec in schema::all() {
        for text in std::iter::once(&spec.description).chain(spec.enum_descriptions.iter()) {
            assert!(
                !text.contains("d(") && !text.contains("{nls"),
                "{}: {text}",
                spec.key
            );
        }
    }
    // The settings the editor shows have text.
    for spec in schema::implemented() {
        // The bundle builds this one's text with a function the generator does not run.
        let known_empty = ["terminal.integrated.profiles.osx"];
        if !known_empty.contains(&spec.key.as_str()) {
            assert!(
                !spec.description.is_empty(),
                "{} has no description",
                spec.key
            );
        }
    }
}

#[test]
fn the_schema_is_sorted_and_keys_are_unique() {
    assert!(!schema::all().is_empty());
    let mut seen = HashSet::new();
    for spec in schema::all() {
        assert!(seen.insert(spec.key.as_str()), "duplicate {}", spec.key);
    }
    // One block per category, keys ascending inside it.
    let mut closed: HashSet<&str> = HashSet::new();
    let mut current: Option<&str> = None;
    let mut last_key = "";
    for spec in schema::all() {
        if current != Some(spec.category.as_str()) {
            if let Some(done) = current {
                closed.insert(done);
            }
            assert!(
                !closed.contains(spec.category.as_str()),
                "category {:?} appears twice",
                spec.category
            );
            current = Some(spec.category.as_str());
            last_key = "";
        }
        assert!(
            last_key < spec.key.as_str(),
            "{last_key} before {}",
            spec.key
        );
        last_key = spec.key.as_str();
    }
}

#[test]
fn exclude_settings_have_151_1_descriptions_and_pattern_properties() {
    let files = schema::get("files.exclude").unwrap();
    assert_eq!(
        files.description,
        r#"Configure [glob patterns](https://aka.ms/vscode-glob-patterns) for excluding files and folders. The File Explorer hides matching paths using the case sensitivity of the workspace folder's file system. Prefix a pattern with `!` to show matching files and folders even if another pattern excludes them, for example `"!node_modules/@types": true`. Refer to the `#search.exclude#` setting to define search-specific excludes. Refer to the `#explorer.excludeGitIgnore#` setting for ignoring files based on your `.gitignore`."#
    );
    let pp = files
        .pattern_properties
        .get("^\\s*!")
        .expect("files.exclude ! patternProperties");
    assert_eq!(pp["type"], serde_json::Value::String("boolean".into()));
    assert_eq!(
        pp["description"].as_str().unwrap(),
        r#"An exception: files and folders that match the glob pattern after the `!`, and everything inside them, are not excluded even if another pattern excludes them. Version control folders such as `.git` stay excluded unless the pattern names them. Set to true or false to enable or disable the exception."#
    );

    let search = schema::get("search.exclude").unwrap();
    assert_eq!(
        search.description,
        r#"Configure [glob patterns](https://code.visualstudio.com/docs/editor/codebasics#_advanced-search-options) for excluding files and folders in fulltext searches and file search in quick open. To exclude files from the recently opened list in quick open, patterns must be absolute (for example `**/node_modules/**`). Inherits all glob patterns from the `#files.exclude#` setting. Prefix a pattern with `!` to search matching files and folders even if another pattern, including one from `#files.exclude#`, excludes them."#
    );
    let spp = search
        .pattern_properties
        .get("^\\s*!")
        .expect("search.exclude ! patternProperties");
    assert_eq!(spp["type"], serde_json::Value::String("boolean".into()));
    assert_eq!(
        spp["description"].as_str().unwrap(),
        r#"An exception: files and folders that match the glob pattern after the `!`, and everything inside them, are searched even if another pattern excludes them. Version control folders such as `.git` stay excluded unless the pattern names them. Set to true or false to enable or disable the exception."#
    );
}
