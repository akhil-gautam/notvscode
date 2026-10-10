//! User themes: VS Code theme files kept outside the app.
use nv_theme::{Rgba, ThemeError, ThemeKind, list_user_themes, load_user_theme};
use std::path::Path;

fn write(dir: &Path, name: &str, text: &str) -> std::path::PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    path
}

#[test]
fn a_user_theme_file_loads_and_lists_by_name() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "mine.json",
        r##"{ "name": "My Theme", "type": "light", "colors": { "editor.background": "#ffeedd" },
              "tokenColors": [{ "scope": "comment", "settings": { "foreground": "#112233" } }] }"##,
    );
    // No `name`: the file stem; no `type`: dark.
    write(
        dir.path(),
        "Zed.json",
        r##"{ "colors": { "editor.background": "#101010" } }"##,
    );
    write(dir.path(), "notes.txt", "not a theme");
    write(dir.path(), "broken.json", "{ nope");
    let listed = list_user_themes(dir.path());
    let labels: Vec<_> = listed.iter().map(|e| (e.label.as_str(), e.kind)).collect();
    assert_eq!(
        labels,
        [("My Theme", ThemeKind::Light), ("Zed", ThemeKind::Dark)]
    );
    let theme = load_user_theme(&listed[0].path).unwrap();
    assert_eq!(theme.name, "My Theme");
    assert_eq!(theme.kind, ThemeKind::Light);
    assert_eq!(
        theme.color("editor.background"),
        Some(Rgba::rgb(0xff, 0xee, 0xdd))
    );
    assert_eq!(load_user_theme(&listed[1].path).unwrap().name, "Zed");
    assert!(list_user_themes(&dir.path().join("missing")).is_empty());
}

#[test]
fn type_hc_maps_to_high_contrast_dark() {
    let dir = tempfile::tempdir().unwrap();
    let hc = write(dir.path(), "hc.json", r##"{ "type": "hc", "colors": {} }"##);
    let hc_light = write(
        dir.path(),
        "hcl.json",
        r##"{ "type": "hcLight", "colors": {} }"##,
    );
    assert_eq!(
        load_user_theme(&hc).unwrap().kind,
        ThemeKind::HighContrastDark
    );
    assert_eq!(
        load_user_theme(&hc_light).unwrap().kind,
        ThemeKind::HighContrastLight
    );
    // The high contrast column supplies the defaults.
    assert!(
        load_user_theme(&hc)
            .unwrap()
            .color("contrastBorder")
            .is_some()
    );
}

#[test]
fn a_broken_theme_file_is_an_error_not_a_panic() {
    let dir = tempfile::tempdir().unwrap();
    let broken = write(dir.path(), "broken.json", "{ nope");
    assert!(matches!(load_user_theme(&broken), Err(ThemeError::Json(_))));
    assert!(matches!(
        load_user_theme(&dir.path().join("absent.json")),
        Err(ThemeError::Read(_))
    ));
    let array = write(dir.path(), "array.json", "[1]");
    assert!(load_user_theme(&array).is_err());
}

#[test]
fn includes_resolve_next_to_the_file_and_among_the_embedded_themes() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "base.json",
        r##"{ "colors": { "editor.foreground": "#abcdef" } }"##,
    );
    let child = write(
        dir.path(),
        "child.json",
        r##"{ "include": "./base.json", "colors": { "editor.background": "#000001" } }"##,
    );
    let theme = load_user_theme(&child).unwrap();
    assert_eq!(
        theme.color("editor.foreground"),
        Some(Rgba::rgb(0xab, 0xcd, 0xef))
    );
    let on_builtin = write(
        dir.path(),
        "on_builtin.json",
        r##"{ "include": "./dark_modern.json", "colors": { "editor.background": "#000002" } }"##,
    );
    assert!(
        load_user_theme(&on_builtin)
            .unwrap()
            .color("sideBar.background")
            .is_some()
    );
    let missing = write(
        dir.path(),
        "missing.json",
        r##"{ "include": "./nope.json" }"##,
    );
    assert!(matches!(
        load_user_theme(&missing),
        Err(ThemeError::MissingInclude(_))
    ));
}

/// The listing reads and parses a file only when it changed (its modified time or size): a
/// file whose stamp is the one listed before is not read again, an edited one is.
#[test]
fn listing_reads_a_theme_file_only_when_it_changed() {
    let dir = tempfile::tempdir().unwrap();
    let file = write(
        dir.path(),
        "a.json",
        r##"{ "name": "Alpha", "colors": {} }"##,
    );
    let stamp = std::fs::metadata(&file).unwrap().modified().unwrap();
    assert_eq!(list_user_themes(dir.path())[0].label, "Alpha");
    // The same length and modified time: the listing is not rebuilt.
    std::fs::write(&file, r##"{ "name": "Omega", "colors": {} }"##).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(stamp)
        .unwrap();
    assert_eq!(
        list_user_themes(dir.path())[0].label,
        "Alpha",
        "not read again"
    );
    // A changed modified time: read again.
    let later = stamp + std::time::Duration::from_secs(5);
    std::fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(later)
        .unwrap();
    assert_eq!(list_user_themes(dir.path())[0].label, "Omega");
    // A file added or removed shows at once.
    write(
        dir.path(),
        "b.json",
        r##"{ "name": "Beta", "colors": {} }"##,
    );
    assert_eq!(list_user_themes(dir.path()).len(), 2);
    std::fs::remove_file(dir.path().join("b.json")).unwrap();
    assert_eq!(list_user_themes(dir.path()).len(), 1);
}
