//! notvscode's own themes: ten packs of a day and a night half, their contrast, the template a
//! user starts from and the pack files made from it.
use nv_theme::{
    ColorRegistry, FIELDS, PACKS, Palette, Rgba, Theme, ThemeFile, ThemeKind, Variant,
    builtin_theme_id, contrast, known_captures, list_user_themes, load_theme_file, read_theme_file,
    template, theme_json,
};

fn halves() -> impl Iterator<Item = (&'static str, Variant, Palette, Theme)> {
    PACKS.iter().flat_map(|p| {
        Variant::BOTH.map(|v| (p.id(v), v, p.palette(v), Theme::builtin(p.id(v)).unwrap()))
    })
}

/// `over` painted on opaque `ground`.
fn painted(over: Rgba, ground: Rgba) -> Rgba {
    let at = |o: f32, g: f32| g + (o - g) * over.a;
    Rgba {
        r: at(over.r, ground.r),
        g: at(over.g, ground.g),
        b: at(over.b, ground.b),
        a: 1.,
    }
}

#[test]
fn ten_packs_each_with_a_light_day_and_a_dark_night() {
    assert_eq!(PACKS.len(), 10);
    for (id, variant, palette, theme) in halves() {
        assert_eq!(theme.name, id);
        assert_eq!(builtin_theme_id(id), Some(id));
        assert_eq!(theme.skipped_entries(), 0, "{id}");
        let white = contrast(palette.background, Rgba::rgb(255, 255, 255));
        match variant {
            Variant::Day => assert!(theme.kind == ThemeKind::Light && white < 1.3, "{id}"),
            Variant::Night => assert!(theme.kind == ThemeKind::Dark && white > 10., "{id}"),
        }
        // A malformed color in the table would be this magenta.
        assert!(!palette.colors().contains(&Rgba::rgb(255, 0, 255)), "{id}");
    }
    for pack in PACKS {
        assert!(!pack.tagline.is_empty());
        for own in nv_theme::BUILTIN_THEMES {
            assert!(!own.label.contains(pack.name), "{} is VS Code's", pack.name);
        }
    }
}

/// Every color the packs set is one VS Code has, and none that its own default theme sets is
/// left to a default that belongs to other colors.
#[test]
fn a_pack_sets_every_color_that_dark_2026_sets() {
    let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../assets/themes");
    let read = |file: &str| -> serde_json::Value {
        let text = std::fs::read_to_string(assets.join(file)).unwrap();
        serde_json::from_str(&nv_jsonc::strip_comments(&text)).unwrap()
    };
    let json = theme_json(&PACKS[0].palette(Variant::Day), Variant::Day, None);
    let ours = json["colors"].as_object().unwrap();
    let mut missing = Vec::new();
    let mut file = "2026-dark.json".to_string();
    loop {
        let theme = read(&file);
        for key in theme["colors"]
            .as_object()
            .into_iter()
            .flat_map(|c| c.keys())
        {
            if !ours.contains_key(key) && !missing.contains(key) {
                missing.push(key.clone());
            }
        }
        match theme["include"].as_str() {
            Some(next) => file = next.trim_start_matches("./").to_string(),
            None => break,
        }
    }
    missing.sort();
    assert!(missing.is_empty(), "not set: {}", missing.join(" "));
    let registry = ColorRegistry::builtin();
    let unknown: Vec<_> = ours.keys().filter(|k| !registry.contains(k)).collect();
    assert!(unknown.is_empty(), "not VS Code's: {unknown:?}");
}

/// Text is held to WCAG AA (4.5:1), the main text to AAA (7:1), wherever the app puts it.
#[test]
fn every_pack_is_easy_to_read() {
    let pairs: &[(&str, &str, f32)] = &[
        ("editor.foreground", "editor.background", 7.),
        ("editor.foreground", "editor.lineHighlightBackground", 7.),
        ("editor.foreground", "editor.selectionBackground", 7.),
        (
            "editor.foreground",
            "editor.inactiveSelectionBackground",
            7.,
        ),
        ("sideBar.foreground", "sideBar.background", 7.),
        (
            "list.activeSelectionForeground",
            "list.activeSelectionBackground",
            4.5,
        ),
        (
            "list.inactiveSelectionForeground",
            "list.inactiveSelectionBackground",
            7.,
        ),
        ("list.hoverForeground", "list.hoverBackground", 7.),
        ("menu.selectionForeground", "menu.selectionBackground", 4.5),
        ("descriptionForeground", "editor.background", 4.5),
        ("descriptionForeground", "sideBar.background", 4.5),
        ("descriptionForeground", "list.hoverBackground", 4.5),
        ("input.placeholderForeground", "input.background", 4.5),
        ("tab.inactiveForeground", "tab.inactiveBackground", 4.5),
        ("tab.activeForeground", "tab.activeBackground", 7.),
        ("editorLineNumber.foreground", "editor.background", 4.5),
        (
            "editorLineNumber.activeForeground",
            "editor.background",
            4.5,
        ),
        ("editorCursor.foreground", "editor.background", 4.5),
        ("textLink.foreground", "editor.background", 4.5),
        ("textLink.foreground", "sideBar.background", 4.5),
        ("list.highlightForeground", "sideBar.background", 4.5),
        ("button.foreground", "button.background", 4.5),
        ("button.foreground", "button.hoverBackground", 4.5),
        (
            "button.secondaryForeground",
            "button.secondaryBackground",
            7.,
        ),
        ("badge.foreground", "badge.background", 4.5),
        (
            "activityBarBadge.foreground",
            "activityBarBadge.background",
            4.5,
        ),
        (
            "titleBar.activeForeground",
            "titleBar.activeBackground",
            4.5,
        ),
        (
            "titleBar.inactiveForeground",
            "titleBar.inactiveBackground",
            3.,
        ),
        ("activityBar.foreground", "activityBar.background", 4.5),
        (
            "activityBar.inactiveForeground",
            "activityBar.background",
            3.,
        ),
        ("activityBar.activeBorder", "activityBar.background", 3.),
        ("statusBar.foreground", "statusBar.background", 4.5),
        ("statusBar.foreground", "statusBarItem.hoverBackground", 4.5),
        ("errorForeground", "sideBar.background", 4.5),
        ("editorError.foreground", "editor.background", 4.5),
        ("editorWarning.foreground", "sideBar.background", 4.5),
        ("editorInfo.foreground", "sideBar.background", 4.5),
        (
            "gitDecoration.addedResourceForeground",
            "sideBar.background",
            4.5,
        ),
        (
            "gitDecoration.modifiedResourceForeground",
            "sideBar.background",
            4.5,
        ),
        (
            "gitDecoration.deletedResourceForeground",
            "sideBar.background",
            4.5,
        ),
        (
            "gitDecoration.conflictingResourceForeground",
            "sideBar.background",
            4.5,
        ),
        ("notifications.foreground", "notifications.background", 7.),
        (
            "quickInputList.focusHighlightForeground",
            "quickInputList.focusBackground",
            4.5,
        ),
        (
            "gitDecoration.addedResourceForeground",
            "list.activeSelectionBackground",
            3.,
        ),
        (
            "gitDecoration.modifiedResourceForeground",
            "list.activeSelectionBackground",
            3.,
        ),
        (
            "gitDecoration.deletedResourceForeground",
            "list.activeSelectionBackground",
            3.,
        ),
        (
            "inputValidation.errorForeground",
            "inputValidation.errorBackground",
            4.5,
        ),
        (
            "inputValidation.warningForeground",
            "inputValidation.warningBackground",
            4.5,
        ),
        ("input.border", "sideBar.background", 1.8),
    ];
    let mut low = Vec::new();
    for (id, _, _, theme) in halves() {
        let color = |key: &str| {
            theme
                .color(key)
                .unwrap_or_else(|| panic!("{id} does not color {key}"))
        };
        let background = color("editor.background");
        let mut check = |what: &str, fg: Rgba, ground: Rgba, want: f32| {
            let got = contrast(painted(fg, ground), ground);
            if got < want {
                low.push(format!("{id}: {what} {got:.2} < {want}"));
            }
        };
        for (fg, bg, want) in pairs {
            let ground = painted(color(bg), background);
            check(&format!("{fg} on {bg}"), color(fg), ground, *want);
        }
        for capture in known_captures() {
            let fg = theme
                .style_for_capture(capture)
                .foreground
                .unwrap_or_else(|| panic!("{id} does not color {capture}"));
            let line = color("editor.lineHighlightBackground");
            check(capture, fg, background, 4.5);
            check(&format!("{capture} on the current line"), fg, line, 4.5);
            let selected = color("editor.selectionBackground");
            check(&format!("{capture} selected"), fg, selected, 3.);
            let found = painted(color("editor.findMatchBackground"), background);
            check(&format!("{capture} found"), fg, found, 3.);
        }
        for name in [
            "Black", "Red", "Green", "Yellow", "Blue", "Magenta", "Cyan", "White",
        ] {
            for key in [
                format!("terminal.ansi{name}"),
                format!("terminal.ansiBright{name}"),
            ] {
                let want = if name == "Black" { 3. } else { 4.5 };
                check(&key, color(&key), color("terminal.background"), want);
            }
        }
        for n in 1..=6 {
            let key = format!("editorBracketHighlight.foreground{n}");
            check(&key, color(&key), background, 4.5);
        }
    }
    assert!(
        low.is_empty(),
        "{} hard to read:\n{}",
        low.len(),
        low.join("\n")
    );
}

fn distance(a: Rgba, b: Rgba) -> f32 {
    ((a.r - b.r).powi(2) + (a.g - b.g).powi(2) + (a.b - b.b).powi(2)).sqrt()
}

/// No two packs look alike, nor like a theme VS Code ships; and inside one, the main kinds of
/// code differ from each other.
#[test]
fn every_pack_has_a_look_of_its_own() {
    let look = |p: &Palette| {
        [
            p.background,
            p.sidebar,
            p.frame,
            p.statusbar,
            p.accent,
            p.keyword,
            p.string,
            p.function,
        ]
    };
    let apart = |a: &Palette, b: &Palette| -> f32 {
        look(a)
            .iter()
            .zip(look(b))
            .map(|(x, y)| distance(*x, y))
            .sum()
    };
    let all: Vec<_> = halves().collect();
    for (i, (a, va, pa, _)) in all.iter().enumerate() {
        for (b, vb, pb, _) in &all[i + 1..] {
            if va == vb {
                assert!(apart(pa, pb) > 0.9, "{a} and {b}: {}", apart(pa, pb));
            }
        }
        for own in nv_theme::BUILTIN_THEMES {
            let theirs = nv_theme::palette_of(&Theme::builtin(own.id).unwrap());
            assert!(
                apart(pa, &theirs) > 0.9,
                "{a} and {}: {}",
                own.id,
                apart(pa, &theirs)
            );
        }
        let code = [
            pa.keyword,
            pa.string,
            pa.number,
            pa.function,
            pa.ty,
            pa.comment,
        ];
        for (n, x) in code.iter().enumerate() {
            for y in &code[n + 1..] {
                assert!(
                    distance(*x, *y) > 0.12,
                    "{a}: {} and {} look the same",
                    x.to_hex(),
                    y.to_hex()
                );
            }
        }
    }
}

#[test]
fn the_template_is_a_pack_that_explains_every_color() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mine.json");
    for pack in PACKS {
        let text = template(pack, "My \"Own\" Theme");
        for (field, help) in FIELDS {
            assert_eq!(
                text.matches(&format!("\"{field}\": \"#")).count(),
                2,
                "{field}"
            );
            assert_eq!(text.matches(&format!("// {help}\n")).count(), 2, "{help}");
        }
        std::fs::write(&path, &text).unwrap();
        let read = read_theme_file(&path).unwrap();
        assert_eq!(read.name, "My \"Own\" Theme");
        assert!(read.notes.is_empty(), "{:?}", read.notes);
        for (n, v) in Variant::BOTH.into_iter().enumerate() {
            assert_eq!(
                read.themes[n].3,
                pack.palette(v),
                "the colors survive the file"
            );
        }
    }
}

#[test]
fn a_pack_file_is_a_day_and_a_night_theme() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sunny.json");
    let text = template(&PACKS[1], "Sunny")
        .replacen("#FFF9EA", "#FFFFF0", 1)
        .replacen(
            "\"extra\": {}",
            "\"extra\": { \"editorCursor.foreground\": \"#FF0000\" }",
            1,
        );
    std::fs::write(&path, text).unwrap();
    let listed = list_user_themes(dir.path());
    let labels: Vec<_> = listed.iter().map(|e| (e.label.as_str(), e.kind)).collect();
    assert_eq!(
        labels,
        [
            ("Sunny Day", ThemeKind::Light),
            ("Sunny Night", ThemeKind::Dark)
        ]
    );
    let day = load_theme_file(&listed[0].file()).unwrap();
    assert_eq!(
        (day.name.as_str(), day.kind),
        ("Sunny Day", ThemeKind::Light)
    );
    assert_eq!(day.color("editor.background"), Rgba::parse("#FFFFF0"));
    assert_eq!(day.color("editorCursor.foreground"), Rgba::parse("#FF0000"));
    let night = load_theme_file(&listed[1].file()).unwrap();
    assert_eq!(night.name, "Sunny Night");
    assert_ne!(
        night.color("editorCursor.foreground"),
        Rgba::parse("#FF0000")
    );
}

/// A slip costs one color, not the theme, and the author is told.
#[test]
fn mistakes_in_a_pack_are_pointed_out() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("oops.json");
    let start = PACKS[0].palette(Variant::Night);
    std::fs::write(
        &path,
        "{ \"night\": { \"background\": \"#101010\", \"text\": \"#202020\", \"accent\": \"pink\", \"sidebr\": \"#111111\", }, }",
    )
    .unwrap();
    let read = read_theme_file(&path).unwrap();
    assert_eq!(read.themes.len(), 1, "only a night half");
    assert_eq!(read.themes[0].0, "oops Night", "named after the file");
    assert_eq!(read.themes[0].3.accent, start.accent, "the starter's color");
    let notes = read.notes.join("\n");
    for said in [
        "night accent \"pink\" is not a color",
        "night has no “sidebar”",
        "night has an unknown “sidebr”",
        "night text is hard to read on its background (1.2:1, aim for 4.5:1)",
    ] {
        assert!(notes.contains(said), "{said} in\n{notes}");
    }
    let day = load_theme_file(&ThemeFile {
        path,
        variant: Some(Variant::Day),
        known_as: None,
    });
    assert!(day.unwrap_err().to_string().contains("no \"day\""));
}
