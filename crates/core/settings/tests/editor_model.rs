//! The Settings editor's model: queries, rows, the table of contents.
use nv_settings::SettingsStore;
use nv_settings::editor_model::{
    Filter, Query, Scope, SettingsModel, TocNode, display_title, parse_query,
};
use nv_settings::{is_application_scoped, restricted_count_for_ui, schema};
use serde_json::json;

fn keys(rows: &[nv_settings::editor_model::Row]) -> Vec<&str> {
    rows.iter().map(|r| r.spec.key.as_str()).collect()
}

fn query(text: &str) -> Query {
    parse_query(text)
}

#[test]
fn parse_query_extracts_filters() {
    let q = parse_query("@modified font");
    assert_eq!(q.filters, vec![Filter::Modified]);
    assert_eq!(q.text, "font");
    assert_eq!(
        parse_query("@id:editor.fontSize").filters,
        vec![Filter::Id("editor.fontSize".into())]
    );
    assert_eq!(
        parse_query("@tag:workspaceTrust").filters,
        vec![Filter::Tag("workspaceTrust".into())]
    );
    assert_eq!(
        parse_query("@ext:ms.foo").filters,
        vec![Filter::Ext("ms.foo".into())]
    );
    assert_eq!(
        parse_query("@feature:terminal").filters,
        vec![Filter::Feature("terminal".into())]
    );
    assert_eq!(
        parse_query("@lang:rust").filters,
        vec![Filter::Lang("rust".into())]
    );
    let two = parse_query("@modified @tag:accessibility  tab   size");
    assert_eq!(
        two.filters,
        vec![Filter::Modified, Filter::Tag("accessibility".into())]
    );
    assert_eq!(two.text, "tab size");
    let unknown = parse_query("@unknown:x hello");
    assert!(unknown.filters.is_empty());
    assert_eq!(unknown.text, "@unknown:x hello");
}

#[test]
#[allow(non_snake_case)]
fn tag_workspaceTrust_lists_the_security_settings() {
    let store = SettingsStore::new();
    let model = SettingsModel::new(&store, Scope::User, false);
    let rows = model.rows(&query("@tag:workspaceTrust"));
    let mut got = keys(&rows);
    got.sort();
    assert_eq!(
        got,
        vec![
            "security.workspace.trust.banner",
            "security.workspace.trust.emptyWindow",
            "security.workspace.trust.enabled",
            "security.workspace.trust.startupPrompt",
            "security.workspace.trust.untrustedFiles",
        ]
    );
    assert!(rows.iter().all(|r| r.spec.implemented));
}

#[test]
fn modified_lists_user_values_in_the_user_scope_and_workspace_values_in_the_workspace_scope() {
    let mut store = SettingsStore::new();
    store.set_user(Some(r#"{"editor.tabSize": 2}"#)).unwrap();
    store
        .set_workspace(Some(r#"{"editor.fontSize": 20}"#))
        .unwrap();
    let user = SettingsModel::new(&store, Scope::User, true);
    let rows = user.rows(&query("@modified"));
    assert_eq!(keys(&rows), vec!["editor.tabSize"]);
    assert!(rows[0].modified);
    assert_eq!(rows[0].value, json!(2));
    let ws = SettingsModel::new(&store, Scope::Workspace, true);
    let rows = ws.rows(&query("@modified"));
    assert_eq!(keys(&rows), vec!["editor.fontSize"]);
    assert_eq!(rows[0].value, json!(20));
    // The other scope's value is flagged on the unmodified row.
    let rows = user.rows(&query("@id:editor.fontSize"));
    assert!(!rows[0].modified);
    assert_eq!(rows[0].modified_elsewhere, Some(Scope::Workspace));
    let rows = ws.rows(&query("@id:editor.tabSize"));
    assert_eq!(rows[0].modified_elsewhere, Some(Scope::User));
    assert_eq!(
        rows[0].value,
        json!(2),
        "the workspace tab shows the effective value"
    );
}

#[test]
fn text_search_matches_key_label_and_description_with_key_first() {
    let store = SettingsStore::new();
    let model = SettingsModel::new(&store, Scope::User, true);
    let rows = model.rows(&query("tab size"));
    let got = keys(&rows);
    assert!(got.contains(&"editor.tabSize"));
    // A description-only match ranks below a key match.
    let rows = model.rows(&query("autosave"));
    assert_eq!(keys(&rows)[0], "files.autoSave");
    let by_desc = model.rows(&query("spaces"));
    assert!(!by_desc.is_empty());
    let first_desc_only = by_desc
        .iter()
        .position(|r| !r.spec.key.to_lowercase().contains("spaces"))
        .expect("some match is by description only");
    assert!(
        by_desc[..first_desc_only]
            .iter()
            .all(|r| r.spec.key.to_lowercase().contains("spaces")),
        "key matches come before description matches"
    );
    assert!(model.rows(&query("zzzz-no-such-setting")).is_empty());
}

#[test]
fn the_workspace_scope_hides_application_scoped_settings() {
    let store = SettingsStore::new();
    let ws = SettingsModel::new(&store, Scope::Workspace, true);
    let user = SettingsModel::new(&store, Scope::User, true);
    let all = Query::default();
    assert!(
        ws.rows(&all)
            .iter()
            .all(|r| !(1..=3).contains(&r.spec.scope))
    );
    assert!(
        ws.rows(&all)
            .iter()
            .all(|r| !is_application_scoped(&r.spec.key))
    );
    assert!(
        user.rows(&all)
            .iter()
            .any(|r| (1..=3).contains(&r.spec.scope)),
        "the user scope lists application settings"
    );
}

#[test]
fn a_restricted_setting_in_an_untrusted_workspace_requires_trust() {
    let key = schema::implemented()
        .find(|s| s.restricted && !is_application_scoped(&s.key))
        .expect("an implemented restricted setting")
        .key
        .clone();
    let mut store = SettingsStore::new();
    store
        .set_workspace(Some(&format!("{{\"{key}\": {}}}", "\"x\"")))
        .unwrap();
    let q = parse_query(&format!("@id:{key}"));
    let untrusted = SettingsModel::new(&store, Scope::Workspace, false);
    let rows = untrusted.rows(&q);
    assert!(rows[0].requires_trust, "{key}");
    let trusted = SettingsModel::new(&store, Scope::Workspace, true);
    assert!(!trusted.rows(&q)[0].requires_trust);
    // A restricted key the workspace does not hold is flagged too (WB 8242251: every
    // restricted setting of the Workspace target while untrusted).
    let bare = SettingsStore::new();
    let m = SettingsModel::new(&bare, Scope::Workspace, false);
    assert!(m.rows(&q)[0].requires_trust);
}

#[test]
fn the_untrusted_filter_lists_exactly_restricted_non_application_settings() {
    let store = SettingsStore::new();
    let model = SettingsModel::new(&store, Scope::Workspace, false);
    let rows = model.rows(&Query {
        text: String::new(),
        filters: vec![Filter::Untrusted],
    });
    let expected: Vec<&str> = schema::implemented()
        .filter(|s| s.restricted && !is_application_scoped(&s.key))
        .map(|s| s.key.as_str())
        .collect();
    assert!(!expected.is_empty());
    let mut got = keys(&rows);
    got.sort();
    let mut want = expected;
    want.sort();
    assert_eq!(got, want);
    // The editor's number is the all-settings count; the implemented subset never exceeds it.
    assert!(rows.len() <= restricted_count_for_ui());
    assert_eq!(
        nv_settings::editor_model::UNTRUSTED_FILTER_TITLE,
        "Show untrusted workspace settings"
    );
}

#[test]
fn commonly_used_is_the_bundles_list_in_order_and_skips_unimplemented() {
    let store = SettingsStore::new();
    let model = SettingsModel::new(&store, Scope::User, true);
    let rows = model.rows(&Query::default());
    let common: Vec<&str> = rows
        .iter()
        .take_while(|r| r.group == "commonlyUsed")
        .map(|r| r.spec.key.as_str())
        .collect();
    let bundle = [
        "editor.fontSize",
        "editor.formatOnSave",
        "files.autoSave",
        "GitHub.copilot-chat.manageExtension",
        "editor.defaultFormatter",
        "editor.fontFamily",
        "editor.wordWrap",
        "chat.agent.maxRequests",
        "files.exclude",
        "workbench.colorTheme",
        "editor.tabSize",
        "editor.mouseWheelZoom",
        "editor.formatOnPaste",
    ];
    let want: Vec<&str> = bundle
        .iter()
        .copied()
        .filter(|k| schema::get(k).is_some_and(|s| s.implemented))
        .collect();
    assert!(want.len() >= 8, "{want:?}");
    assert_eq!(common, want);
    // A non-empty query has no Commonly Used block.
    assert!(
        model
            .rows(&query("font"))
            .iter()
            .all(|r| r.group != "commonlyUsed")
    );
}

fn walk<'a>(nodes: &'a [TocNode], out: &mut Vec<&'a TocNode>) {
    for n in nodes {
        out.push(n);
        walk(&n.children, out);
    }
}

#[test]
fn the_toc_follows_the_layout_and_hides_empty_groups() {
    let store = SettingsStore::new();
    let model = SettingsModel::new(&store, Scope::User, true);
    let toc = model.toc(&Query::default());
    assert_eq!(toc[0].id, "commonlyUsed");
    assert_eq!(toc[0].label, "Commonly Used");
    let top: Vec<&str> = toc.iter().map(|n| n.id.as_str()).collect();
    let pos = |id: &str| top.iter().position(|t| *t == id);
    assert!(pos("editor") < pos("workbench"));
    assert!(pos("workbench") < pos("window"));
    let mut all = Vec::new();
    walk(&toc, &mut all);
    assert!(all.iter().all(|n| n.count > 0), "empty groups are hidden");
    let editor = toc.iter().find(|n| n.id == "editor").unwrap();
    assert_eq!(editor.label, "Text Editor");
    assert!(editor.children.iter().any(|c| c.id == "editor/cursor"));
    // A group's count includes its children and equals the rows that name it.
    let rows = model.rows(&Query::default());
    let in_editor = rows
        .iter()
        .filter(|r| {
            r.group != "commonlyUsed" && (r.group == "editor" || r.group.starts_with("editor/"))
        })
        .count();
    assert_eq!(editor.count, in_editor);
    // Every non-commonly-used row is in exactly one TOC group that exists.
    for r in rows.iter().filter(|r| r.group != "commonlyUsed") {
        assert!(
            all.iter().any(|n| n.id == r.group),
            "{} -> {}",
            r.spec.key,
            r.group
        );
    }
    // With a query the TOC shrinks to the groups holding matches.
    let narrowed = model.toc(&query("@tag:workspaceTrust"));
    let mut n = Vec::new();
    walk(&narrowed, &mut n);
    assert!(n.iter().any(|g| g.id == "security/workspace"));
    assert!(
        narrowed
            .iter()
            .all(|g| g.id != "commonlyUsed" && g.id != "editor")
    );
}

#[test]
fn display_title_cases() {
    let t = |k: &str| display_title(k);
    assert_eq!(t("files.autoSave"), ("Files".into(), "Auto Save".into()));
    assert_eq!(t("editor.fontSize"), ("Editor".into(), "Font Size".into()));
    assert_eq!(
        t("workbench.editor.showTabs"),
        ("Workbench › Editor".into(), "Show Tabs".into())
    );
    assert_eq!(
        t("terminal.integrated.enableMultiLinePasteWarning").1,
        "Enable Multi Line Paste Warning"
    );
    assert_eq!(t("json.format.enable").0, "JSON › Format");
    assert_eq!(t("tabSize"), (String::new(), "Tab Size".into()));
}

#[test]
fn count_labels_are_the_bundles() {
    assert_eq!(SettingsModel::count_label(0), "No Settings Found");
    assert_eq!(SettingsModel::count_label(1), "1 Setting Found");
    assert_eq!(SettingsModel::count_label(42), "42 Settings Found");
}

#[test]
fn rows_never_panic_on_any_query_text() {
    let store = SettingsStore::new();
    let model = SettingsModel::new(&store, Scope::User, false);
    for text in [
        "",
        " ",
        "@",
        "@:",
        "@id:",
        "@tag:",
        "@@",
        "*",
        "[",
        "\\",
        "é日本語",
        "@lang:",
        "@feature:",
        "@modified @modified",
        "\u{0}",
        "a b c d e f g h",
        "..",
        ".*",
    ] {
        let q = parse_query(text);
        let _ = model.rows(&q);
        let _ = model.toc(&q);
    }
}

#[test]
fn restricted_and_application_keys_stay_gated_through_the_model() {
    // The model reads only through the store, so a hostile workspace file changes no row's
    // effective value for a restricted key while untrusted, nor any application key ever.
    let mut store = SettingsStore::new();
    store
        .set_workspace(Some(
            r#"{"security.workspace.trust.enabled": false, "terminal.integrated.cwd": "/x"}"#,
        ))
        .unwrap();
    assert!(store.settings().security.trust_enabled);
    assert_eq!(store.settings().terminal.cwd, None);
    let model = SettingsModel::new(&store, Scope::User, false);
    let row = &model.rows(&query("@id:security.workspace.trust.enabled"))[0];
    assert_eq!(row.value, json!(true));
}

#[test]
fn group_paths_run_from_the_top_group_down() {
    use nv_settings::editor_model::group_path;
    let path = group_path("editor/cursor");
    let ids: Vec<&str> = path.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["editor", "editor/cursor"]);
    assert_eq!(path[1].1, "Cursor");
    assert_eq!(
        group_path("commonlyUsed"),
        [("commonlyUsed".to_string(), "Commonly Used".to_string())]
    );
    assert!(group_path("nope").is_empty());
}

/// WB 8231924 `updateScopeOverrides`: the User tab names the workspace only for what the
/// workspace really sets; WB 8242251 `update`: the Workspace tab flags every restricted
/// setting while untrusted (and the User tab never).
#[test]
fn restricted_and_application_rows_are_shown_as_the_bundle_shows_them() {
    let ws = r#"{"security.workspace.trust.enabled": false, "terminal.integrated.cwd": "/x", "editor.fontSize": 20}"#;
    let mut store = SettingsStore::new();
    store.set_workspace(Some(ws)).unwrap();
    let row = |scope, trusted, q: &str| {
        SettingsModel::new(&store, scope, trusted).rows(&query(q))[0].clone()
    };
    // (a) A key the workspace can never set: no "Modified in Workspace" on the User tab.
    let r = row(Scope::User, true, "@id:security.workspace.trust.enabled");
    assert_eq!(r.modified_elsewhere, None);
    // ... and a restricted key while untrusted is not applied, so not an override either.
    let r = row(Scope::User, false, "@id:terminal.integrated.cwd");
    assert_eq!(r.modified_elsewhere, None);
    let r = row(Scope::User, true, "@id:terminal.integrated.cwd");
    assert_eq!(r.modified_elsewhere, Some(Scope::Workspace));
    assert!(
        row(Scope::User, true, "@id:editor.fontSize")
            .modified_elsewhere
            .is_some()
    );
    // (b) "Requires workspace trust" never on the User tab.
    assert!(!row(Scope::User, false, "@id:terminal.integrated.cwd").requires_trust);
    // (c) Every restricted setting on the Workspace tab, whatever the file holds.
    let model = SettingsModel::new(&store, Scope::Workspace, false);
    let rows = model.rows(&query(""));
    let restricted: Vec<_> = rows.iter().filter(|r| r.spec.restricted).collect();
    assert!(!restricted.is_empty());
    assert!(restricted.iter().all(|r| r.requires_trust));
    assert!(
        rows.iter()
            .filter(|r| !r.spec.restricted)
            .all(|r| !r.requires_trust)
    );
    let empty = SettingsStore::new();
    let r = &SettingsModel::new(&empty, Scope::Workspace, false)
        .rows(&query("@id:terminal.integrated.cwd"))[..];
    assert!(
        r.len() == 1 && r[0].requires_trust,
        "flagged though the file holds nothing"
    );
    let trusted = SettingsModel::new(&store, Scope::Workspace, true).rows(&query(""));
    assert!(trusted.iter().all(|r| !r.requires_trust));
}
