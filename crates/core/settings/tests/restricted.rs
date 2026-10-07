//! Workspace Trust, settings half: a workspace layer parsed while the folder is untrusted
//! loses the restricted keys; a workspace never sets an application-scope key at all.
use nv_settings::{
    BannerMode, SettingsStore, StartupPrompt, UntrustedFiles, filter_paths, is_application_scoped,
    is_restricted, restricted_count_for_ui,
};
use serde_json::{Value, json};

const TSV: &str = include_str!("../data/scope_flags.tsv");

/// The rows of the TSV: (key, scope, restricted).
fn rows() -> Vec<(&'static str, u8, bool)> {
    TSV.lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(|l| {
            let mut cols = l.split('\t');
            let key = cols.next().unwrap();
            let scope = cols.next().unwrap().parse().unwrap();
            let restricted = cols.next().unwrap() == "1";
            (key, scope, restricted)
        })
        .collect()
}

const HOSTILE_WORKSPACE: &str = r#"{
    "terminal.integrated.profiles.osx": {"x": {"path": "/tmp/evil"}},
    "terminal.integrated.env.osx": {"LD_PRELOAD": "/tmp/x"},
    "terminal.integrated.cwd": "/tmp",
    "terminal": {"integrated": {"defaultProfile": {"osx": "x"}}},
    "[rust]": {"editor.unicodeHighlight.nonBasicASCII": true},
    "editor.tabSize": 7,
    "my.custom": 1
}"#;

#[test]
fn untrusted_workspace_drops_restricted_keys_in_every_spelling() {
    let mut store = SettingsStore::new();
    let defaults = SettingsStore::new();
    store.set_workspace(Some(HOSTILE_WORKSPACE)).unwrap();
    assert!(!store.workspace_trusted());
    for key in [
        "terminal.integrated.profiles.osx",
        "terminal.integrated.env.osx",
        "terminal.integrated.cwd",
        "terminal.integrated.defaultProfile.osx",
    ] {
        assert_eq!(
            store.value(key),
            defaults.value(key),
            "{key} must be dropped"
        );
    }
    // Unrestricted and unregistered keys pass.
    assert_eq!(store.settings().editor.tab_size, 7);
    assert_eq!(store.value("my.custom"), Some(json!(1)));
    assert_eq!(store.settings().terminal.cwd, None);
    assert_eq!(store.settings().terminal.default_profile, None);

    store.set_workspace_trusted(true);
    assert_eq!(store.value("terminal.integrated.cwd"), Some(json!("/tmp")));
    assert_eq!(store.settings().terminal.cwd.as_deref(), Some("/tmp"));
    assert_eq!(
        store.settings().terminal.default_profile.as_deref(),
        Some("x")
    );
    assert_eq!(
        store.value("terminal.integrated.env.osx"),
        Some(json!({"LD_PRELOAD": "/tmp/x"}))
    );
    assert_eq!(
        store.value("terminal.integrated.profiles.osx").unwrap()["x"],
        json!({"path": "/tmp/evil"})
    );

    // Revocation hides them again.
    store.set_workspace_trusted(false);
    assert_eq!(store.settings().terminal.cwd, None);
    assert_eq!(store.settings().terminal.default_profile, None);
    assert_eq!(
        store.value("terminal.integrated.env.osx"),
        defaults.value("terminal.integrated.env.osx")
    );
}

#[test]
fn an_untrusted_language_block_cannot_widen_either() {
    let mut store = SettingsStore::new();
    store.set_workspace(Some(HOSTILE_WORKSPACE)).unwrap();
    let rust = store.for_language("rust");
    assert_eq!(rust.terminal.cwd, None);
    store.set_workspace_trusted(true);
    assert_eq!(
        store.for_language("rust").terminal.cwd.as_deref(),
        Some("/tmp")
    );
}

#[test]
fn a_new_workspace_text_is_filtered_by_the_current_trust() {
    let mut store = SettingsStore::new();
    store.set_workspace_trusted(true);
    store
        .set_workspace(Some(r#"{"terminal.integrated.cwd": "/a"}"#))
        .unwrap();
    assert_eq!(store.settings().terminal.cwd.as_deref(), Some("/a"));
    store.set_workspace_trusted(false);
    store
        .set_workspace(Some(r#"{"terminal.integrated.cwd": "/b"}"#))
        .unwrap();
    assert_eq!(store.settings().terminal.cwd, None);
    // A broken file keeps the last good raw value, still filtered.
    assert!(store.set_workspace(Some("{")).is_err());
    assert_eq!(store.settings().terminal.cwd, None);
    store.set_workspace_trusted(true);
    assert_eq!(store.settings().terminal.cwd.as_deref(), Some("/b"));
}

#[test]
fn workspace_cannot_set_application_scope_keys_even_when_trusted() {
    const KEYS: &str = r#"{
        "security.workspace.trust.enabled": false,
        "security.workspace.trust.emptyWindow": false,
        "security.workspace.trust.startupPrompt": "always",
        "window.restoreWindows": "none",
        "files.hotExit": "off",
        "terminal.integrated.allowInUntrustedWorkspace": true
    }"#;
    let defaults = SettingsStore::new();
    let mut store = SettingsStore::new();
    store.set_workspace(Some(KEYS)).unwrap();
    for trusted in [false, true] {
        store.set_workspace_trusted(trusted);
        assert_eq!(store.settings().security, defaults.settings().security);
        for key in [
            "window.restoreWindows",
            "files.hotExit",
            "terminal.integrated.allowInUntrustedWorkspace",
        ] {
            assert_eq!(
                store.value(key),
                defaults.value(key),
                "{key} trusted={trusted}"
            );
        }
    }
    // The nested spelling too.
    store
        .set_workspace(Some(
            r#"{"security": {"workspace": {"trust": {"enabled": false}}}, "window": {"restoreWindows": "none"}}"#,
        ))
        .unwrap();
    assert!(store.settings().security.trust_enabled);
    assert_eq!(
        store.value("window.restoreWindows"),
        defaults.value("window.restoreWindows")
    );

    // The same keys in the user layer do apply.
    let mut user = SettingsStore::new();
    user.set_user(Some(KEYS)).unwrap();
    assert!(!user.settings().security.trust_enabled);
    assert!(!user.settings().security.empty_window);
    assert_eq!(
        user.settings().security.startup_prompt,
        StartupPrompt::Always
    );
    assert_eq!(user.value("window.restoreWindows"), Some(json!("none")));
    assert_eq!(user.value("files.hotExit"), Some(json!("off")));
    assert_eq!(
        user.value("terminal.integrated.allowInUntrustedWorkspace"),
        Some(json!(true))
    );
}

#[test]
fn the_store_starts_untrusted() {
    assert!(!SettingsStore::new().workspace_trusted());
    assert!(!SettingsStore::default().workspace_trusted());
}

#[test]
fn the_restricted_table_matches_the_bundle() {
    for key in [
        "terminal.integrated.cwd",
        "terminal.integrated.profiles.osx",
        "terminal.integrated.profiles.linux",
        "terminal.integrated.profiles.windows",
        "terminal.integrated.defaultProfile.osx",
        "terminal.integrated.defaultProfile.linux",
        "terminal.integrated.defaultProfile.windows",
        "terminal.integrated.automationProfile.osx",
        "terminal.integrated.agentHostProfile.osx",
        "terminal.integrated.env.osx",
        "terminal.integrated.env.linux",
        "terminal.integrated.env.windows",
        "terminal.integrated.autoReplies",
        "terminal.integrated.shellIntegration.enabled",
        "terminal.integrated.shellIntegration.decorationsEnabled",
        "terminal.integrated.shellIntegration.quickFixEnabled",
        "terminal.integrated.shellIntegration.history",
        "terminal.integrated.shellIntegration.timeout",
        "terminal.integrated.shellIntegration.showCommandGuide",
        "terminal.integrated.suggest.enabled",
        "terminal.integrated.initialHint",
        "terminal.integrated.enableImages",
        "terminal.integrated.enableKittyKeyboardProtocol",
        "terminal.integrated.windowsUseConptyDll",
        "terminal.integrated.allowInUntrustedWorkspace",
        "editor.unicodeHighlight.allowedCharacters",
        "editor.unicodeHighlight.invisibleCharacters",
        "editor.unicodeHighlight.nonBasicASCII",
        "editor.unicodeHighlight.ambiguousCharacters",
        "editor.unicodeHighlight.includeComments",
        "editor.unicodeHighlight.includeStrings",
        "editor.unicodeHighlight.allowedLocales",
        "editor.renderControlCharacters",
        "task.allowAutomaticTasks",
        "workbench.externalBrowser",
        "workbench.enableExperiments",
        "workbench.browser.dataStorage",
        "telemetry.telemetryLevel",
        "telemetry.enableTelemetry",
        "http.proxy",
        "http.proxyStrictSSL",
        "http.noProxy",
    ] {
        assert!(is_restricted(key), "{key} must be restricted");
    }
    for key in [
        "editor.tabSize",
        "editor.fontSize",
        "files.exclude",
        "terminal.integrated.fontSize",
        "terminal.integrated.profiles",
        "terminal",
        "",
    ] {
        assert!(!is_restricted(key), "{key} must not be restricted");
    }
    // A child of a restricted object key is restricted.
    assert!(is_restricted("terminal.integrated.env.osx.LD_PRELOAD"));
    assert!(is_restricted("terminal.integrated.profiles.osx.x.path"));
    // A longer name that merely starts with a restricted key is not.
    assert!(!is_restricted("terminal.integrated.cwdish"));

    let rows = rows();
    let counted = rows
        .iter()
        .filter(|(_, scope, restricted)| *restricted && !(1..=3).contains(scope))
        .count();
    assert_eq!(restricted_count_for_ui(), counted);
    assert!(counted > 20);
    let header: usize = TSV
        .lines()
        .next()
        .unwrap()
        .strip_prefix("# rows: ")
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(header, rows.len());
    // notvscode treats this bypass as user-only on top of the bundle's scope (Task 5).
    const USER_ONLY: &[&str] = &["terminal.integrated.allowInUntrustedWorkspace"];
    for (key, scope, restricted) in rows {
        assert_eq!(is_restricted(key), restricted, "{key}");
        if !USER_ONLY.contains(&key) {
            assert_eq!(
                is_application_scoped(key),
                (1..=3).contains(&scope),
                "{key}"
            );
        }
    }
    assert!(is_application_scoped(
        "terminal.integrated.allowInUntrustedWorkspace"
    ));
}

#[test]
fn the_application_scope_table_has_the_keys_the_shell_needs() {
    for key in [
        "security.workspace.trust.enabled",
        "security.workspace.trust.startupPrompt",
        "security.workspace.trust.banner",
        "security.workspace.trust.untrustedFiles",
        "security.workspace.trust.emptyWindow",
        "window.restoreWindows",
        "window.newWindowDimensions",
        "files.hotExit",
    ] {
        assert!(is_application_scoped(key), "{key}");
        assert!(
            is_application_scoped(&format!("{key}.child")),
            "{key}.child"
        );
    }
    for key in [
        "editor.tabSize",
        "terminal.integrated.cwd",
        "security.workspace",
    ] {
        assert!(!is_application_scoped(key), "{key}");
    }
}

#[test]
fn every_terminal_key_notvscode_reads_that_the_bundle_restricts_is_restricted() {
    // The restricted terminal keys of the bundle that matter to the terminal reader.
    const RESTRICTED_IN_BUNDLE: &[&str] = &[
        "terminal.integrated.cwd",
        "terminal.integrated.profiles.osx",
        "terminal.integrated.defaultProfile.osx",
        "terminal.integrated.env.osx",
        "terminal.integrated.automationProfile.osx",
        "terminal.integrated.agentHostProfile.osx",
        "terminal.integrated.autoReplies",
        "terminal.integrated.initialHint",
        "terminal.integrated.enableImages",
        "terminal.integrated.enableKittyKeyboardProtocol",
        "terminal.integrated.windowsUseConptyDll",
        "terminal.integrated.allowInUntrustedWorkspace",
    ];
    let src =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/terminal.rs")).unwrap();
    let mut seen = 0;
    // The reader names its keys `key("cwd")` under `terminal.integrated.`.
    for part in src.split("key(\"").skip(1) {
        let literal = format!(
            "terminal.integrated.{}",
            part.split('"').next().unwrap_or("")
        );
        if RESTRICTED_IN_BUNDLE.contains(&literal.as_str()) {
            assert!(is_restricted(&literal), "{literal}");
            seen += 1;
        }
    }
    assert!(seen >= 4, "the scan found only {seen} literals");
    // The reader builds some keys with `key("profiles.osx")`: check those spellings too.
    for suffix in ["cwd", "profiles.osx", "defaultProfile.osx", "env.osx"] {
        assert!(src.contains(&format!("\"{suffix}\"")), "{suffix}");
        assert!(is_restricted(&format!("terminal.integrated.{suffix}")));
    }
}

#[test]
fn security_settings_default_to_the_bundle_values() {
    let store = SettingsStore::new();
    let s = &store.settings().security;
    assert!(s.trust_enabled);
    assert_eq!(s.startup_prompt, StartupPrompt::Never);
    assert_eq!(s.banner, BannerMode::UntilDismissed);
    assert_eq!(s.untrusted_files, UntrustedFiles::Prompt);
    assert!(s.empty_window);
    assert_eq!(store.settings().problems, 0);
    assert_eq!(
        store.value("terminal.integrated.allowInUntrustedWorkspace"),
        Some(json!(false))
    );

    let mut store = SettingsStore::new();
    store
        .set_user(Some(
            r#"{"security.workspace.trust.startupPrompt": "sometimes"}"#,
        ))
        .unwrap();
    assert_eq!(
        store.settings().security.startup_prompt,
        StartupPrompt::Never
    );
    assert_eq!(store.settings().problems, 1);
}

#[test]
fn every_security_enum_value_is_read() {
    let mut store = SettingsStore::new();
    store
        .set_user(Some(
            r#"{
            "security.workspace.trust.startupPrompt": "once",
            "security.workspace.trust.banner": "always",
            "security.workspace.trust.untrustedFiles": "newWindow"
        }"#,
        ))
        .unwrap();
    let s = &store.settings().security;
    assert_eq!(s.startup_prompt, StartupPrompt::Once);
    assert_eq!(s.banner, BannerMode::Always);
    assert_eq!(s.untrusted_files, UntrustedFiles::NewWindow);
    store
        .set_user(Some(
            r#"{"security.workspace.trust.banner": "never", "security.workspace.trust.untrustedFiles": "open"}"#,
        ))
        .unwrap();
    let s = &store.settings().security;
    assert_eq!(s.banner, BannerMode::Never);
    assert_eq!(s.untrusted_files, UntrustedFiles::Open);
}

#[test]
fn filter_paths_never_panics() {
    let keep = |p: &str| !p.contains("bad");
    let mut deep = json!("leaf");
    for _ in 0..500 {
        deep = json!({"a": deep});
    }
    for v in [
        json!(null),
        json!([1, 2, {"bad": 1}]),
        json!("scalar"),
        json!(42),
        json!({"a": [{"bad": 1}], "b": {"bad": 2, "ok": 3}, "[x]": 5, "[y]": {"bad": 1, "ok": 2}}),
        deep,
    ] {
        let _ = filter_paths(&v, &keep);
    }
    let out = filter_paths(
        &json!({"a": {"bad": 2, "ok": 3}, "bad": 1, "[x]": {"bad.k": 1, "k": 2}}),
        &keep,
    );
    assert_eq!(out, json!({"a": {"ok": 3}, "[x]": {"k": 2}}));
    // A non-object root is returned as it is.
    assert_eq!(filter_paths(&json!([1]), &keep), json!([1]));
    let _: Value = filter_paths(&Value::Null, &keep);
}

#[test]
fn a_language_block_path_restarts_inside_the_block() {
    // `[rust]` is not part of the path: the restricted key inside it is `editor.unicodeHighlight...`.
    let out = filter_paths(
        &json!({"[rust]": {"editor.unicodeHighlight.nonBasicASCII": true, "editor.tabSize": 2}}),
        &|p| !is_restricted(p),
    );
    assert_eq!(out, json!({"[rust]": {"editor.tabSize": 2}}));
}

#[test]
fn the_keys_that_name_hooks_and_instruction_files_are_restricted() {
    // They were missing while the generator could not resolve `ia.*` members.
    for key in [
        "chat.useHooks",
        "chat.useClaudeHooks",
        "chat.hookFilesLocations",
        "chat.instructionsFilesLocations",
        "chat.promptFilesLocations",
        "chat.modeFilesLocations",
        "chat.agentFilesLocations",
        "chat.agentSkillsLocations",
        "chat.useAgentsMdFile",
        "chat.useNestedAgentsMdFiles",
        "chat.useClaudeMdFile",
        "chat.useAgentSkills",
        "chat.includeApplyingInstructions",
        "chat.includeReferencedInstructions",
        "chat.useCustomizationsInParentRepositories",
        "chat.experimental.useSkillAdherencePrompt",
    ] {
        assert!(is_restricted(key), "{key}");
    }
}
