use nv_icons::{FONT, Icon};
use std::collections::HashSet;

fn u16_at(font: &[u8], o: usize) -> u16 {
    u16::from_be_bytes([font[o], font[o + 1]])
}

fn u32_at(font: &[u8], o: usize) -> u32 {
    u32::from_be_bytes([font[o], font[o + 1], font[o + 2], font[o + 3]])
}

/// Offset of the table tagged `tag`.
fn table(font: &[u8], tag: &[u8; 4]) -> usize {
    let tables = u16_at(font, 4) as usize;
    (0..tables)
        .map(|i| 12 + 16 * i)
        .find(|&rec| &font[rec..rec + 4] == tag)
        .map(|rec| u32_at(font, rec + 8) as usize)
        .unwrap_or_else(|| panic!("font has no {} table", String::from_utf8_lossy(tag)))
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

/// Offsets of the font's Unicode `cmap` subtables with their formats: (0,3)/(3,1) format 4
/// and (0,4)/(3,10) format 12. CoreText may read either, so both must map every glyph.
fn unicode_subtables(font: &[u8]) -> Vec<(usize, u16)> {
    let cmap = table(font, b"cmap");
    let subtables = u16_at(font, cmap + 2) as usize;
    (0..subtables)
        .map(|i| cmap + 4 + 8 * i)
        .filter(|&r| {
            matches!(
                (u16_at(font, r), u16_at(font, r + 2)),
                (3, 1) | (0, 3) | (3, 10) | (0, 4)
            )
        })
        .map(|r| cmap + u32_at(font, r + 4) as usize)
        .map(|sub| (sub, u16_at(font, sub)))
        .collect()
}

/// Glyph id for `cp` in a format-4 subtable at `sub`; 0 = missing.
fn format4_glyph(font: &[u8], sub: usize, cp: u32) -> u16 {
    let u16_at = |o: usize| u16_at(font, o);
    let seg_x2 = u16_at(sub + 6) as usize;
    let ends = sub + 14;
    let starts = ends + seg_x2 + 2;
    let deltas = starts + seg_x2;
    let range_offsets = deltas + seg_x2;
    for s in 0..seg_x2 / 2 {
        let (end, start) = (u16_at(ends + 2 * s) as u32, u16_at(starts + 2 * s) as u32);
        if cp < start || cp > end {
            continue;
        }
        let delta = u16_at(deltas + 2 * s);
        let ro = u16_at(range_offsets + 2 * s) as usize;
        if ro == 0 {
            return (cp as u16).wrapping_add(delta);
        }
        let at = range_offsets + 2 * s + ro + 2 * (cp - start) as usize;
        let g = u16_at(at);
        return if g == 0 { 0 } else { g.wrapping_add(delta) };
    }
    0
}

/// Glyph id for `cp` in a format-12 subtable at `sub`; 0 = missing.
fn format12_glyph(font: &[u8], sub: usize, cp: u32) -> u32 {
    let groups = u32_at(font, sub + 12) as usize;
    (0..groups)
        .map(|g| sub + 16 + 12 * g)
        .find_map(|g| {
            let (start, end) = (u32_at(font, g), u32_at(font, g + 4));
            (start..=end)
                .contains(&cp)
                .then(|| u32_at(font, g + 8) + (cp - start))
        })
        .unwrap_or(0)
}

/// Glyph ids for `cp` in every Unicode subtable.
fn glyph_ids(font: &[u8], cp: u32) -> Vec<u32> {
    unicode_subtables(font)
        .into_iter()
        .map(|(sub, format)| match format {
            4 => format4_glyph(font, sub, cp) as u32,
            12 => format12_glyph(font, sub, cp),
            other => panic!("unexpected cmap format {other}"),
        })
        .collect()
}

#[test]
fn the_font_has_format_4_and_format_12_unicode_tables() {
    let formats: HashSet<_> = unicode_subtables(FONT)
        .into_iter()
        .map(|(_, f)| f)
        .collect();
    assert_eq!(formats, HashSet::from([4, 12]));
}

#[test]
fn every_icon_is_a_glyph_in_the_bundled_font() {
    for icon in Icon::ALL {
        let ids = glyph_ids(FONT, icon.codepoint());
        assert!(
            ids.iter().all(|&g| g != 0),
            "{} (U+{:04X}) is missing from codicon.ttf: {ids:?}",
            icon.name(),
            icon.codepoint()
        );
        assert!(
            ids.windows(2).all(|w| w[0] == w[1]),
            "subtables disagree: {ids:?}"
        );
    }
    assert!(
        glyph_ids(FONT, 0x41).iter().all(|&g| g == 0),
        "the font has no letters but m"
    );
}

/// gpui_macos skips any font without an 'm' glyph ("font 'codicon' has no 'm' character and
/// was not loaded"), so the bundled font maps U+006D to an empty glyph (tools/patch-codicon.py).
#[test]
fn the_bundled_font_maps_m_so_gpui_loads_it() {
    let ids = glyph_ids(FONT, 'm' as u32);
    assert!(ids.iter().all(|&g| g != 0), "U+006D is missing: {ids:?}");
    let icons: HashSet<u32> = Icon::ALL
        .iter()
        .flat_map(|i| glyph_ids(FONT, i.codepoint()))
        .collect();
    assert!(
        !icons.contains(&ids[0]),
        "'m' must not reuse an icon's glyph"
    );
}

/// The derived font changes nothing about the icons. A TrueType rasterizer places an outline
/// by its left side bearing relative to the glyph header's `xMin`, so recomputing the headers'
/// bounding boxes (Codicons' say x 0) without the bearings shifts every icon left.
#[test]
fn the_icons_glyphs_and_metrics_are_the_upstream_fonts() {
    let upstream: &[u8] = include_bytes!("../../../../assets/fonts/codicon.upstream.ttf");
    let (ours, theirs) = (glyphs(FONT), glyphs(upstream));
    assert_eq!(ours.len(), theirs.len() + 1, "one glyph added, 'm'");
    for (g, (a, b)) in ours.iter().zip(&theirs).enumerate() {
        assert_eq!(a, b, "glyph {g} differs from the upstream font");
    }
}

#[test]
fn names_and_codepoints_are_unique() {
    let names: HashSet<_> = Icon::ALL.iter().map(|i| i.name()).collect();
    let cps: HashSet<_> = Icon::ALL.iter().map(|i| i.codepoint()).collect();
    assert_eq!(names.len(), Icon::ALL.len());
    assert_eq!(cps.len(), Icon::ALL.len());
    assert_eq!(Icon::Files.glyph(), '\u{EAF0}');
    assert_eq!(Icon::Close.name(), "close");
}
