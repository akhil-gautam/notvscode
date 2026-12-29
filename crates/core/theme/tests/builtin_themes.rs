//! The nineteen color themes VS Code bundles (`theme-defaults` and the eight theme extensions):
//! their ids, labels and kinds, that each loads, and that the embedded files are the shipped ones.
use nv_theme::{BUILTIN_THEMES, ColorRegistry, Theme, ThemeCategory, ThemeKind};

/// `(id, label, uiTheme, file)` of `contributes.themes` of the bundle's theme extensions.
const THEMES: [(&str, &str, &str, &str); 19] = [
    ("Light 2026", "Light 2026", "vs", "2026-light.json"),
    ("Dark 2026", "Dark 2026", "vs-dark", "2026-dark.json"),
    ("Dark+", "Dark+", "vs-dark", "dark_plus.json"),
    ("Dark Modern", "Dark Modern", "vs-dark", "dark_modern.json"),
    ("Light+", "Light+", "vs", "light_plus.json"),
    ("Light Modern", "Light Modern", "vs", "light_modern.json"),
    (
        "Visual Studio Dark",
        "Dark (Visual Studio)",
        "vs-dark",
        "dark_vs.json",
    ),
    (
        "Visual Studio Light",
        "Light (Visual Studio)",
        "vs",
        "light_vs.json",
    ),
    (
        "Default High Contrast",
        "Dark High Contrast",
        "hc-black",
        "hc_black.json",
    ),
    (
        "Default High Contrast Light",
        "Light High Contrast",
        "hc-light",
        "hc_light.json",
    ),
    ("Abyss", "Abyss", "vs-dark", "abyss-color-theme.json"),
    (
        "Kimbie Dark",
        "Kimbie Dark",
        "vs-dark",
        "kimbie-dark-color-theme.json",
    ),
    ("Monokai", "Monokai", "vs-dark", "monokai-color-theme.json"),
    (
        "Monokai Dimmed",
        "Monokai Dimmed",
        "vs-dark",
        "dimmed-monokai-color-theme.json",
    ),
    (
        "Quiet Light",
        "Quiet Light",
        "vs",
        "quietlight-color-theme.json",
    ),
    ("Red", "Red", "vs-dark", "Red-color-theme.json"),
    (
        "Solarized Dark",
        "Solarized Dark",
        "vs-dark",
        "solarized-dark-color-theme.json",
    ),
    (
        "Solarized Light",
        "Solarized Light",
        "vs",
        "solarized-light-color-theme.json",
    ),
    (
        "Tomorrow Night Blue",
        "Tomorrow Night Blue",
        "vs-dark",
        "tomorrow-night-blue-color-theme.json",
    ),
];

#[test]
fn nineteen_themes_with_the_bundles_ids_labels_and_kinds() {
    assert_eq!(BUILTIN_THEMES.len(), 19);
    for (theme, (id, label, ui_theme, _)) in BUILTIN_THEMES.iter().zip(THEMES) {
        assert_eq!((theme.id, theme.label), (id, label));
        assert_eq!(Some(theme.kind), ThemeKind::from_ui_theme(ui_theme), "{id}");
    }
    assert_eq!(
        ThemeKind::from_ui_theme("hc-black"),
        Some(ThemeKind::HighContrastDark)
    );
    assert_eq!(
        ThemeKind::from_ui_theme("hc-light"),
        Some(ThemeKind::HighContrastLight)
    );
    assert_eq!(ThemeKind::from_ui_theme("nope"), None);
    assert_eq!(
        ThemeKind::HighContrastLight.category(),
        ThemeCategory::HighContrast
    );
    assert_eq!(ThemeKind::Light.category(), ThemeCategory::Light);
    assert_eq!(ThemeKind::Dark.category(), ThemeCategory::Dark);
}

#[test]
fn every_builtin_theme_loads_and_resolves_its_includes() {
    for theme in &BUILTIN_THEMES {
        let loaded =
            Theme::builtin(theme.id).unwrap_or_else(|| panic!("{} did not load", theme.id));
        assert_eq!(loaded.name, theme.id);
        assert_eq!(loaded.kind, theme.kind, "{}", theme.id);
        assert_eq!(loaded.skipped_entries(), 0, "{}", theme.id);
        // Every theme sets the editor colors itself or through its includes.
        assert!(loaded.color("editor.background").is_some(), "{}", theme.id);
    }
    // The label names the same theme.
    assert_eq!(
        Theme::builtin("Dark High Contrast").unwrap().name,
        "Default High Contrast"
    );
}

#[test]
fn high_contrast_themes_use_the_hc_default_columns() {
    let dark = Theme::builtin("Default High Contrast").unwrap();
    let light = Theme::builtin("Default High Contrast Light").unwrap();
    assert_eq!(dark.kind, ThemeKind::HighContrastDark);
    assert_eq!(light.kind, ThemeKind::HighContrastLight);
    // `contrastBorder` has a default in the hcDark / hcLight columns only.
    assert!(dark.color("contrastBorder").is_some());
    assert!(light.color("contrastBorder").is_some());
    assert!(
        Theme::builtin("Dark Modern")
            .unwrap()
            .color("contrastBorder")
            .is_none()
    );
    assert!(
        Theme::builtin("Light Modern")
            .unwrap()
            .color("contrastBorder")
            .is_none()
    );
}

/// The VS Code release the embedded theme files were copied from.
const REFERENCE_RELEASE: &str = "1.143.0";

#[test]
fn the_embedded_files_equal_the_installed_vs_code_files_when_present() {
    // `NV_VSCODE_APP` names a copy of the reference release; the installed app updates itself.
    let named = std::env::var_os("NV_VSCODE_APP");
    let app = std::path::PathBuf::from(
        named
            .clone()
            .unwrap_or_else(|| "/Applications/Visual Studio Code.app".into()),
    )
    .join("Contents/Resources/app");
    let release = std::fs::read_to_string(app.join("package.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|json| Some(json.get("version")?.as_str()?.to_string()));
    if release.as_deref() != Some(REFERENCE_RELEASE) {
        assert!(
            named.is_none(),
            "NV_VSCODE_APP is {release:?}, not {REFERENCE_RELEASE}"
        );
        return;
    }
    let app = app.join("extensions");
    let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../assets/themes");
    // The new files are the shipped ones; the first eight come from the release the color
    // registry was extracted from.
    let mut compared = 0;
    for (_, _, _, file) in &THEMES[8..] {
        let extension = match *file {
            "hc_black.json" | "hc_light.json" => "theme-defaults",
            "abyss-color-theme.json" => "theme-abyss",
            "kimbie-dark-color-theme.json" => "theme-kimbie-dark",
            "monokai-color-theme.json" => "theme-monokai",
            "dimmed-monokai-color-theme.json" => "theme-monokai-dimmed",
            "quietlight-color-theme.json" => "theme-quietlight",
            "Red-color-theme.json" => "theme-red",
            "solarized-dark-color-theme.json" => "theme-solarized-dark",
            "solarized-light-color-theme.json" => "theme-solarized-light",
            _ => "theme-tomorrow-night-blue",
        };
        let installed = app.join(extension).join("themes").join(file);
        let Ok(shipped) = std::fs::read(&installed) else {
            continue;
        };
        assert_eq!(std::fs::read(assets.join(file)).unwrap(), shipped, "{file}");
        compared += 1;
    }
    assert!(compared == 0 || compared == 11, "{compared}");
}

#[test]
fn every_color_key_in_every_theme_is_in_the_registry() {
    let registry = ColorRegistry::builtin();
    let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../assets/themes");
    let mut unknown = Vec::new();
    for (id, _, _, file) in THEMES {
        let text = std::fs::read_to_string(assets.join(file)).unwrap();
        let value: serde_json::Value =
            serde_json::from_str(&nv_jsonc::strip_comments(&text)).unwrap();
        let colors = value.get("colors").and_then(|c| c.as_object());
        for key in colors.into_iter().flat_map(|c| c.keys()) {
            if !registry.contains(key) {
                unknown.push(format!("{id}: {key}"));
            }
        }
    }
    // A theme may carry keys of a newer release than the registry; none is expected here.
    assert!(unknown.is_empty(), "{unknown:#?}");
}
