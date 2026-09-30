use nv_icon_theme::{IconTheme, NOTICE, SETI_FONT, languages};
use nv_theme::Rgba;
use std::path::Path;

fn icon(name: &str) -> (u32, String) {
    let i = IconTheme::seti()
        .icon_for_path(Path::new(name), false)
        .unwrap();
    (
        i.character as u32,
        i.color.map(|c| c.to_hex()).unwrap_or_default(),
    )
}

#[test]
fn seti_resolves_names_extensions_languages_and_the_default() {
    let seti = IconTheme::seti();
    assert_eq!(seti.font_size_percent, 150.0);
    // Extension.
    assert_eq!(icon("main.rs").0, icon("lib.rs").0);
    assert_ne!(icon("main.rs"), icon("notes.txt"));
    // File names win over extensions.
    assert_ne!(icon("tsconfig.json"), icon("data.json"));
    assert_ne!(icon("README.md"), icon("notes.md"));
    // Longest extension first: `.spec.ts` / `.d.ts`-style keys beat `.ts`.
    let raw: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../assets/icon-themes/vs-seti-icon-theme.json"
    ))
    .unwrap();
    let exts = raw["fileExtensions"].as_object().unwrap();
    let multi = "spec.ts";
    // (`ts` itself comes from the `typescript` language id.)
    assert_ne!(icon("a.spec.ts"), icon("a.ts"));
    let multi_icon = &raw["iconDefinitions"][exts[multi].as_str().unwrap()];
    let got = IconTheme::seti()
        .file_icon(Path::new(&format!("x.{multi}")), None, false)
        .unwrap();
    assert_eq!(
        format!("\\{:X}", got.character as u32),
        multi_icon["fontCharacter"].as_str().unwrap()
    );
    // Language id: `.sh` has no extension entry in Seti, only the `shellscript` language.
    assert!(!exts.contains_key("sh"));
    assert_eq!(
        languages().language_for_path(Path::new("run.sh")),
        Some("shellscript")
    );
    let def = &raw["iconDefinitions"][raw["languageIds"]["shellscript"].as_str().unwrap()];
    assert_eq!(
        format!("\\{:X}", icon("run.sh").0),
        def["fontCharacter"].as_str().unwrap()
    );
    // Unknown files get `_default` (#d4d7d6).
    assert_eq!(icon("mystery.zzz"), (0xE023, "#d4d7d6".to_string()));
    // Case-insensitive.
    assert_eq!(icon("MAIN.RS"), icon("main.rs"));
}

#[test]
fn light_themes_use_the_light_overrides() {
    let seti = IconTheme::seti();
    let dark = seti.icon_for_path(Path::new("x.zzz"), false).unwrap();
    let light = seti.icon_for_path(Path::new("x.zzz"), true).unwrap();
    assert_eq!(dark.character, light.character);
    assert_ne!(dark.color, light.color);
    assert_eq!(light.color, Rgba::parse("#bfc2c1"));
}

#[test]
fn language_table_follows_vs_code_precedence() {
    let l = languages();
    assert_eq!(
        l.language_for_path(Path::new("/a/Dockerfile")),
        Some("dockerfile")
    );
    assert_eq!(
        l.language_for_path(Path::new("/a/Dockerfile.dev")),
        Some("dockerfile")
    );
    assert_eq!(
        l.language_for_path(Path::new("/a/tsconfig.base.json")),
        Some("jsonc")
    );
    assert_eq!(l.language_for_path(Path::new("/a/x.json")), Some("json"));
    assert_eq!(
        l.language_for_path(Path::new("/a/.bashrc")),
        Some("shellscript")
    );
    assert_eq!(l.language_for_path(Path::new("/a/X.PY")), Some("python"));
    assert_eq!(l.language_for_path(Path::new("/a/none.zzz")), None);
    assert_eq!(l.alias("shellscript"), Some("Shell Script"));
}

#[test]
fn a_broken_theme_is_an_error_and_the_font_is_bundled() {
    assert!(IconTheme::from_json("{").is_err());
    let t = IconTheme::from_json(
        r#"{"iconDefinitions": {"a": {"fontCharacter": "\\E001"}}, "file": "a"}"#,
    )
    .unwrap();
    let i = t.file_icon(Path::new("x"), None, false).unwrap();
    assert_eq!((i.character, i.color), ('\u{E001}', None));
    assert_eq!(&SETI_FONT[..4], &[0, 1, 0, 0]);
}

fn u16_at(font: &[u8], o: usize) -> u16 {
    u16::from_be_bytes([font[o], font[o + 1]])
}

fn u32_at(font: &[u8], o: usize) -> u32 {
    u32::from_be_bytes([font[o], font[o + 1], font[o + 2], font[o + 3]])
}

/// The offset of table `tag` in the font.
fn table(font: &[u8], tag: &[u8; 4]) -> usize {
    (0..u16_at(font, 4) as usize)
        .map(|i| 12 + 16 * i)
        .find(|&rec| &font[rec..rec + 4] == tag)
        .map(|rec| u32_at(font, rec + 8) as usize)
        .expect("font has the table")
}

/// Glyph id of `cp` in each Unicode `cmap` subtable (format 4 or 12); 0 = missing.
fn glyph_ids(font: &[u8], cp: u32) -> Vec<u32> {
    let cmap = table(font, b"cmap");
    (0..u16_at(font, cmap + 2) as usize)
        .map(|i| cmap + 4 + 8 * i)
        .filter(|&r| {
            matches!(
                (u16_at(font, r), u16_at(font, r + 2)),
                (3, 1) | (0, 3) | (3, 10) | (0, 4)
            )
        })
        .map(|r| cmap + u32_at(font, r + 4) as usize)
        .map(|sub| match u16_at(font, sub) {
            4 => format4_glyph(font, sub, cp),
            12 => format12_glyph(font, sub, cp),
            other => panic!("unexpected cmap format {other}"),
        })
        .collect()
}

fn format4_glyph(font: &[u8], sub: usize, cp: u32) -> u32 {
    let seg_x2 = u16_at(font, sub + 6) as usize;
    let ends = sub + 14;
    let starts = ends + seg_x2 + 2;
    let deltas = starts + seg_x2;
    let range_offsets = deltas + seg_x2;
    for s in 0..seg_x2 / 2 {
        let end = u16_at(font, ends + 2 * s) as u32;
        let start = u16_at(font, starts + 2 * s) as u32;
        if cp < start || cp > end {
            continue;
        }
        let delta = u16_at(font, deltas + 2 * s);
        let ro = u16_at(font, range_offsets + 2 * s) as usize;
        if ro == 0 {
            return (cp as u16).wrapping_add(delta) as u32;
        }
        let g = u16_at(font, range_offsets + 2 * s + ro + 2 * (cp - start) as usize);
        return if g == 0 {
            0
        } else {
            g.wrapping_add(delta) as u32
        };
    }
    0
}

fn format12_glyph(font: &[u8], sub: usize, cp: u32) -> u32 {
    (0..u32_at(font, sub + 12) as usize)
        .map(|g| sub + 16 + 12 * g)
        .find_map(|g| {
            let (start, end) = (u32_at(font, g), u32_at(font, g + 4));
            (start..=end)
                .contains(&cp)
                .then(|| u32_at(font, g + 8) + (cp - start))
        })
        .unwrap_or(0)
}

/// Whether glyph `id` has no outline: its `glyf` entry is empty (`loca` offsets equal).
fn glyph_is_empty(font: &[u8], id: u32) -> bool {
    let long = u16_at(font, table(font, b"head") + 50) == 1;
    let loca = table(font, b"loca");
    let at = |i: usize| {
        if long {
            u32_at(font, loca + 4 * i) as usize
        } else {
            2 * u16_at(font, loca + 2 * i) as usize
        }
    };
    at(id as usize) == at(id as usize + 1)
}

/// Each glyph's horizontal metrics (`hmtx`: advance, left side bearing) and its `glyf` bytes
/// (the header's bounding box, then the outline).
fn glyphs(font: &[u8]) -> Vec<((u16, u16), &[u8])> {
    let count = u16_at(font, table(font, b"maxp") + 4) as usize;
    let long_metrics = u16_at(font, table(font, b"hhea") + 34) as usize;
    let long_loca = u16_at(font, table(font, b"head") + 50) == 1;
    let (hmtx, loca, glyf) = (
        table(font, b"hmtx"),
        table(font, b"loca"),
        table(font, b"glyf"),
    );
    let offset = |g: usize| match long_loca {
        true => u32_at(font, loca + 4 * g) as usize,
        false => 2 * u16_at(font, loca + 2 * g) as usize,
    };
    (0..count)
        .map(|g| {
            let metrics = match g < long_metrics {
                true => (u16_at(font, hmtx + 4 * g), u16_at(font, hmtx + 4 * g + 2)),
                false => (
                    u16_at(font, hmtx + 4 * (long_metrics - 1)),
                    u16_at(font, hmtx + 4 * long_metrics + 2 * (g - long_metrics)),
                ),
            };
            (metrics, &font[glyf + offset(g)..glyf + offset(g + 1)])
        })
        .collect()
}

/// The derived font changes nothing about the icons: recomputed bounding boxes would move
/// every icon by its `xMin` (a rasterizer places the outline at bearing - xMin).
#[test]
fn the_icons_glyphs_and_metrics_are_the_upstream_fonts() {
    let upstream: &[u8] = include_bytes!("../../../../assets/fonts/seti.upstream.ttf");
    let (ours, theirs) = (glyphs(SETI_FONT), glyphs(upstream));
    assert_eq!(ours.len(), theirs.len() + 1, "one glyph added, 'm'");
    for (g, (a, b)) in ours.iter().zip(&theirs).enumerate() {
        assert_eq!(a, b, "glyph {g} differs from the upstream font");
    }
}

/// gpui_macos skips a font without an 'm' glyph, so the bundled Seti font maps one: empty,
/// in every Unicode `cmap` subtable (format 4 and 12), and not an icon's.
#[test]
fn the_bundled_font_maps_m_so_gpui_loads_it() {
    let m = glyph_ids(SETI_FONT, 'm' as u32);
    assert!(m.len() >= 2, "format 4 and format 12 tables");
    assert!(m.iter().all(|&g| g != 0 && g == m[0]), "{m:?}");
    assert!(glyph_is_empty(SETI_FONT, m[0]), "'m' is empty");
    let icon = IconTheme::seti()
        .icon_for_path(Path::new("main.rs"), false)
        .unwrap();
    assert!(
        glyph_ids(SETI_FONT, icon.character as u32)
            .iter()
            .all(|&g| g != m[0])
    );
}

#[test]
fn the_notice_carries_seti_uis_mit_licence() {
    // The users' notice (About) quotes the same permission notice as assets/fonts/NOTICE.md.
    let file = include_str!("../../../../assets/fonts/NOTICE.md");
    let seti = &file[file.find("## Seti").expect("a Seti section")..];
    let paragraphs: Vec<&str> = seti
        .split("\n\n")
        .filter(|p| {
            p.starts_with("Permission")
                || p.starts_with("The above")
                || p.starts_with("THE SOFTWARE")
        })
        .collect();
    assert_eq!(paragraphs.len(), 3);
    for p in paragraphs {
        assert!(NOTICE.contains(p.trim()), "{p}");
    }
    assert!(NOTICE.contains("Copyright (c) 2014 Jesse Weed"));
}
