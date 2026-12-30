//! Settings > Themes: the cards, using a pack by day and by night, following the system, and a
//! theme's way out as a template and back in as the user's own.
use crate::support;

use gpui::{Entity, TestAppContext, WindowAppearance};
use nv_shell::{
    globals::ThemeGlobal, settings_editor::SettingsEditor, theme_gallery::slug, theming,
};
use nv_theme::{PACKS, Variant, template};
use std::path::{Path, PathBuf};
use support::{Harness, setup};

fn user_settings(h: &Harness, cx: &mut TestAppContext, text: &str) -> PathBuf {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    let p = path.clone();
    cx.update(|cx| nv_shell::load_user_settings(cx, p));
    cx.run_until_parked();
    path
}

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn click(h: &Harness, cx: &mut TestAppContext, selector: String) {
    h.click(cx, Box::leak(selector.into_boxed_str()));
    cx.run_until_parked();
}

fn theme(cx: &mut TestAppContext) -> String {
    cx.read(|cx| cx.global::<ThemeGlobal>().0.name.clone())
}

fn setting(path: &Path, key: &str) -> Option<String> {
    let text = std::fs::read_to_string(path).unwrap();
    let json: serde_json::Value = serde_json::from_str(&nv_jsonc::strip_comments(&text)).unwrap();
    Some(match json.get(key)? {
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    })
}

fn view(h: &Harness, cx: &mut TestAppContext) -> Entity<SettingsEditor> {
    h.window
        .update(cx, |wb, _, _| {
            wb.settings_editor_view().expect("Settings is open")
        })
        .unwrap()
}

fn yours(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    let view = view(h, cx);
    cx.read(|cx| {
        let gallery = view.read(cx).gallery().expect("the Themes tab");
        gallery.yours.iter().map(|c| c.name.clone()).collect()
    })
}

fn messages(h: &Harness, cx: &mut TestAppContext) -> String {
    h.window
        .update(cx, |wb, _, _| {
            let all = wb
                .notifications()
                .items()
                .iter()
                .map(|n| n.text().to_string());
            all.collect::<Vec<_>>().join("\n")
        })
        .unwrap()
}

fn import(h: &Harness, cx: &mut TestAppContext, path: &Path) {
    h.window
        .update(cx, |wb, window, cx| wb.import_theme_file(path, window, cx))
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn the_themes_tab_shows_every_pack_by_day_and_by_night(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(&h, cx, "{\n}\n");
    run(&h, cx, "workbench.action.openSettings2");
    click(&h, cx, "settings-tab-themes".into());
    for pack in PACKS {
        for v in Variant::BOTH {
            let id = Box::leak(format!("theme-use-{}", slug(pack.id(v))).into_boxed_str());
            let bounds = h
                .bounds(cx, id)
                .unwrap_or_else(|| panic!("{id} is not drawn"));
            assert!(bounds.size.width > gpui::px(150.), "{id}: {bounds:?}");
        }
    }
    assert!(h.bounds(cx, "themes-none-yet").is_some());
    assert!(
        h.bounds(cx, "settings-tree").is_none(),
        "not the settings too"
    );
    // The other tab, and a search, go back to the settings.
    click(&h, cx, "settings-tab-user".into());
    assert!(h.bounds(cx, "settings-tree").is_some());
    click(&h, cx, "settings-tab-themes".into());
    let ed = view(&h, cx);
    h.window
        .update(cx, |_, _, cx| {
            ed.update(cx, |ed, cx| ed.set_query_now("tab size", cx))
        })
        .unwrap();
    cx.run_until_parked();
    assert!(h.bounds(cx, "settings-tree").is_some());
}

#[gpui::test]
fn a_click_shows_the_theme_and_makes_the_pack_the_light_dark_pair(cx: &mut TestAppContext) {
    let h = setup(cx);
    let user = user_settings(&h, cx, "{\n  // mine\n}\n");
    run(&h, cx, "notvscode.themes.open");
    click(&h, cx, "theme-use-grape-soda-night".into());
    assert_eq!(theme(cx), "Grape Soda Night");
    assert_eq!(
        setting(&user, theming::COLOR_THEME).unwrap(),
        "Grape Soda Night"
    );
    run(&h, cx, "workbench.action.toggleLightDarkThemes");
    assert_eq!(theme(cx), "Grape Soda Day");
    assert!(std::fs::read_to_string(&user).unwrap().contains("// mine"));
    assert!(
        view(&h, cx).read_with(cx, |ed, _| ed.gallery().is_some()),
        "still open"
    );
}

#[gpui::test]
fn matching_the_mac_goes_between_the_halves_of_the_pack_in_use(cx: &mut TestAppContext) {
    let h = setup(cx);
    let user = user_settings(&h, cx, "{ \"workbench.colorTheme\": \"Treehouse Night\" }");
    cx.update(|cx| theming::simulate_appearance(cx, Some(WindowAppearance::Dark)));
    run(&h, cx, "notvscode.themes.open");
    click(&h, cx, "themes-follow".into());
    assert_eq!(setting(&user, theming::AUTO_DETECT).unwrap(), "true");
    assert_eq!(theme(cx), "Treehouse Night");
    cx.update(|cx| theming::simulate_appearance(cx, Some(WindowAppearance::Light)));
    cx.run_until_parked();
    assert_eq!(theme(cx), "Treehouse Day");
    // Either half picks the pack; the hour picks the half.
    click(&h, cx, "theme-use-cherry-cola-night".into());
    assert_eq!(theme(cx), "Cherry Cola Day");
    click(&h, cx, "themes-follow".into());
    assert_eq!(setting(&user, theming::AUTO_DETECT).unwrap(), "false");
}

#[gpui::test]
fn surprise_me_is_always_another_pack_and_keeps_day_or_night(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(&h, cx, "{ \"workbench.colorTheme\": \"Paperboy Day\" }");
    for _ in 0..12 {
        let before = theme(cx);
        run(&h, cx, "notvscode.themes.surprise");
        let after = theme(cx);
        assert_ne!(before, after);
        assert!(after.ends_with(" Day"), "{after}");
    }
}

/// The whole way round: export, edit, import, use, edit in place.
#[gpui::test]
fn a_template_is_exported_edited_and_imported(cx: &mut TestAppContext) {
    let h = setup(cx);
    let user = user_settings(
        &h,
        cx,
        "{ \"workbench.colorTheme\": \"Mango Lassi Night\" }",
    );
    run(&h, cx, "notvscode.themes.export");
    let mine = h.dir.join("sunrise.json");
    let chosen = mine.clone();
    cx.simulate_new_path_selection(move |_| Some(chosen));
    cx.run_until_parked();
    let text = std::fs::read_to_string(&mine).unwrap();
    assert!(
        text.contains("\"name\": \"My Mango Lassi\""),
        "from the theme in use"
    );
    let open = h.window.update(cx, |wb, _, _| {
        wb.active_document().and_then(|d| d.path.clone())
    });
    assert_eq!(open.unwrap().unwrap(), mine, "open to be edited");
    assert!(messages(&h, cx).contains("Your template is open"));

    let text = text.replace("My Mango Lassi", "Sunrise").replacen(
        "\"background\": \"#2A1912\"",
        "\"background\": \"#201018\"",
        1,
    );
    assert!(text.contains("#201018"));
    std::fs::write(&mine, &text).unwrap();
    run(&h, cx, "notvscode.themes.import");
    let picked = mine.clone();
    cx.simulate_path_prompt_response(move |_| Some(vec![picked]));
    cx.run_until_parked();
    assert_eq!(theme(cx), "Sunrise Night", "night stays night");
    assert_eq!(yours(&h, cx), ["Sunrise"]);
    assert_eq!(
        setting(&user, theming::PREFERRED_LIGHT).unwrap(),
        "Sunrise Day"
    );
    let copy = h.dir.join("user/themes/sunrise.json");
    assert_eq!(
        std::fs::read_to_string(&copy).unwrap(),
        text,
        "comments and all"
    );
    assert!(messages(&h, cx).contains("“Sunrise” is in your themes."));
    // By day, then a save of the copy: the theme in use follows.
    click(&h, cx, "theme-use-sunrise-day".into());
    assert_eq!(theme(cx), "Sunrise Day");
    std::fs::write(&copy, text.replacen("#FFF9EA", "#FFFFF0", 1)).unwrap();
    cx.update(nv_shell::settings::simulate_theme_file_change);
    cx.run_until_parked();
    let background = cx.read(|cx| cx.global::<ThemeGlobal>().0.color("editor.background"));
    assert_eq!(background, nv_theme::Rgba::parse("#FFFFF0"));
}

#[gpui::test]
fn importing_a_theme_again_asks_before_it_replaces(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(&h, cx, "{\n}\n");
    let file = h.dir.join("a.json");
    let first = template(&PACKS[2], "Mine");
    std::fs::write(&file, &first).unwrap();
    import(&h, cx, &file);
    let copy = h.dir.join("user/themes/mine.json");
    assert!(copy.exists() && !cx.has_pending_prompt());
    // The same file again changes nothing, so nothing is asked.
    import(&h, cx, &file);
    assert!(!cx.has_pending_prompt());
    let second = template(&PACKS[3], "Mine");
    std::fs::write(&file, &second).unwrap();
    import(&h, cx, &file);
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), first);
    import(&h, cx, &file);
    cx.simulate_prompt_answer("Replace");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), second);
    let night = PACKS[3].palette(Variant::Night).background;
    let shown = cx.read(|cx| cx.global::<ThemeGlobal>().0.color("editor.background"));
    assert_eq!(
        shown,
        Some(night),
        "the new colors show, under the same name"
    );
}

/// VS Code theme files come in too; a name of the app's own gives way; what is not a theme is
/// refused with the reason, and nothing is copied.
#[gpui::test]
fn other_files_are_imported_or_refused_plainly(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(&h, cx, "{\n}\n");
    let write = |name: &str, text: &str| {
        let path = h.dir.join(name);
        std::fs::write(&path, text).unwrap();
        path
    };
    let code = write(
        "code.json",
        "{ \"name\": \"Night Owlet\", \"type\": \"dark\", \"colors\": { \"editor.background\": \"#010203\" } }",
    );
    import(&h, cx, &code);
    assert_eq!(theme(cx), "Night Owlet");
    let same = write("same.json", &template(&PACKS[0], "Paperboy"));
    import(&h, cx, &same);
    assert_eq!(theme(cx), "My Paperboy Night");
    assert_eq!(yours(&h, cx), ["My Paperboy", "Night Owlet"]);
    for (name, text, why) in [
        ("words.json", "hello", "it is not a theme file"),
        (
            "other.json",
            "{ \"version\": 1 }",
            "it has no theme colors in it",
        ),
        (
            "half.json",
            "{ \"include\": \"./base.json\", \"colors\": {} }",
            "it needs another file, “./base.json”",
        ),
    ] {
        let path = write(name, text);
        import(&h, cx, &path);
        let said = messages(&h, cx);
        assert!(
            said.contains(&format!("“{name}” was not imported: {why}")),
            "{said}"
        );
    }
    assert_eq!(yours(&h, cx).len(), 2);
    assert_eq!(theme(cx), "My Paperboy Night");
}

#[gpui::test]
fn removing_a_theme_asks_and_goes_back_to_the_default(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(&h, cx, "{\n}\n");
    let file = h.dir.join("a.json");
    std::fs::write(&file, template(&PACKS[4], "Mine")).unwrap();
    import(&h, cx, &file);
    let copy = h.dir.join("user/themes/mine.json");
    let remove = |cx: &mut TestAppContext, answer: &str| {
        let id = h.window.update(cx, |wb, window, cx| {
            wb.remove_theme(copy.clone(), "Mine", window, cx)
        });
        id.unwrap();
        cx.run_until_parked();
        cx.simulate_prompt_answer(answer);
        cx.run_until_parked();
    };
    remove(cx, "Cancel");
    assert!(copy.exists());
    remove(cx, "Move to Trash");
    assert!(!copy.exists());
    assert_eq!(theme(cx), nv_theme::DEFAULT_THEME_ID);
    assert!(yours(&h, cx).is_empty());
    assert!(file.exists(), "the file it came from stays");
}

/// The search box's debounce ends after the tab opened: it leaves the tab only for a query.
#[gpui::test]
fn the_themes_tab_stays_open_and_the_boxes_follow_the_theme(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(&h, cx, "{\n}\n");
    run(&h, cx, "notvscode.themes.open");
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    let ed = view(&h, cx);
    assert!(ed.read_with(cx, |ed, _| ed.gallery().is_some()));
    click(&h, cx, "theme-use-paperboy-day".into());
    let ink = PACKS[0].palette(Variant::Day).text;
    let style = ed.read_with(cx, |ed, cx| ed.search_input().read(cx).style());
    assert_eq!(style.foreground, nv_shell::theme_ext::hsla_of(ink));
}

/// The bar is painted with its own colors, whichever the window's state picks, and its text
/// is readable on them.
#[test]
fn the_status_bar_is_painted_in_the_themes_status_colors() {
    use nv_shell::layout::StatusColors;
    for pack in PACKS {
        for v in Variant::BOTH {
            let theme = nv_theme::Theme::builtin(pack.id(v)).unwrap();
            for (active, folder) in [(true, true), (true, false), (false, true), (false, false)] {
                let c = StatusColors::resolve(&theme, active, folder);
                assert_eq!(c.background, pack.palette(v).statusbar, "{}", pack.id(v));
                let ratio = nv_theme::contrast(c.foreground, c.background);
                assert!(ratio >= 4.5, "{}: {ratio}", pack.id(v));
            }
        }
    }
    // The default theme's is the shell's own color.
    let default = nv_theme::Theme::builtin(nv_theme::DEFAULT_THEME_ID).unwrap();
    assert!(StatusColors::resolve(&default, true, true).matches_shell);
}
