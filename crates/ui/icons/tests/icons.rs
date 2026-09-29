use nv_icons::{FONT, Icon};
use std::collections::HashSet;

/// Glyph id for `cp` from the font's (3,1) or (0,3) format-4 `cmap` subtable; 0 = missing.
fn glyph_id(font: &[u8], cp: u32) -> u16 {
    let u16_at = |o: usize| u16::from_be_bytes([font[o], font[o + 1]]);
    let u32_at = |o: usize| u32::from_be_bytes([font[o], font[o + 1], font[o + 2], font[o + 3]]);
    let tables = u16_at(4) as usize;
    let cmap = (0..tables)
        .map(|i| 12 + 16 * i)
        .find(|&rec| &font[rec..rec + 4] == b"cmap")
        .map(|rec| u32_at(rec + 8) as usize)
        .expect("font has a cmap table");
    let subtables = u16_at(cmap + 2) as usize;
    let sub = (0..subtables)
        .map(|i| cmap + 4 + 8 * i)
        .find(|&r| matches!((u16_at(r), u16_at(r + 2)), (3, 1) | (0, 3)))
        .map(|r| cmap + u32_at(r + 4) as usize)
        .expect("a Unicode BMP subtable");
    assert_eq!(u16_at(sub), 4, "format 4");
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

#[test]
fn every_icon_is_a_glyph_in_the_bundled_font() {
    for icon in Icon::ALL {
        assert_ne!(
            glyph_id(FONT, icon.codepoint()),
            0,
            "{} (U+{:04X}) is missing from codicon.ttf",
            icon.name(),
            icon.codepoint()
        );
    }
    assert_eq!(glyph_id(FONT, 0x41), 0, "the font has no letters");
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
