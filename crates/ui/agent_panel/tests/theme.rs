//! Every codicon the chat view draws is in the bundled font; every color key resolves.
use nv_agent_panel::{ChatColors, codicon, colors::KEYS};
use nv_theme::Theme;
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
fn every_codicon_is_in_the_bundled_font() {
    for (name, c) in codicon::ALL {
        assert_ne!(
            glyph_id(nv_icons::FONT, *c as u32),
            0,
            "{name} (U+{:04X}) is missing from codicon.ttf",
            *c as u32
        );
    }
    let names: HashSet<_> = codicon::ALL.iter().map(|(n, _)| n).collect();
    let chars: HashSet<_> = codicon::ALL.iter().map(|(_, c)| c).collect();
    assert_eq!(names.len(), codicon::ALL.len());
    assert_eq!(chars.len(), codicon::ALL.len());
}

#[test]
fn every_icon_nv_chat_names_is_known() {
    use nv_chat::transcript::{status_icon, tool_icon};
    use nv_threads::{ToolKind as K, ToolStatus as S};
    for kind in [
        K::Read,
        K::Edit,
        K::Delete,
        K::Move,
        K::Search,
        K::Execute,
        K::Think,
        K::Fetch,
        K::SwitchMode,
        K::Other,
    ] {
        assert!(codicon::by_name(tool_icon(kind)).is_some(), "{kind:?}");
    }
    for status in [S::Pending, S::InProgress, S::Completed, S::Failed] {
        if let Some(name) = status_icon(status) {
            assert!(codicon::by_name(name).is_some(), "{status:?}");
        }
    }
}

#[test]
fn chat_colors_resolve_in_every_builtin_theme() {
    // VS Code leaves these unset in its own dark and light themes (transparent borders).
    let unset = ["input.border", "widget.border", "menu.border"];
    for theme in [
        Theme::dark_2026(),
        Theme::light_2026(),
        Theme::dark_modern(),
        Theme::light_modern(),
    ] {
        for key in KEYS {
            if !unset.contains(key) {
                assert!(theme.color(key).is_some(), "{key} in {}", theme.name);
            }
        }
    }
    let c = ChatColors::from_theme(&Theme::dark_2026());
    // Dark 2026's chat bubble: #ffffff13.
    let bubble = gpui::Rgba::from(c.request_background);
    assert_eq!((bubble.r, bubble.a), (1.0, 0x13 as f32 / 255.));
}
