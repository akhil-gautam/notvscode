use nv_icons::{FONT, Icon};
use std::collections::{BTreeMap, HashSet};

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

/// Every `cmap` subtable record (platform, encoding) with the subtable's format.
fn cmap_records(font: &[u8]) -> Vec<(u16, u16, u16)> {
    let cmap = table(font, b"cmap");
    (0..u16_at(font, cmap + 2) as usize)
        .map(|i| cmap + 4 + 8 * i)
        .map(|r| {
            let sub = cmap + u32_at(font, r + 4) as usize;
            (u16_at(font, r), u16_at(font, r + 2), u16_at(font, sub))
        })
        .collect()
}

/// Everything a format-4 or format-12 subtable at `sub` maps: codepoint → glyph id.
fn mappings(font: &[u8], sub: usize, format: u16) -> BTreeMap<u32, u32> {
    let mut out = BTreeMap::new();
    match format {
        4 => {
            let seg_x2 = u16_at(font, sub + 6) as usize;
            let ends = sub + 14;
            let starts = ends + seg_x2 + 2;
            for s in 0..seg_x2 / 2 {
                let (start, end) = (u16_at(font, starts + 2 * s), u16_at(font, ends + 2 * s));
                for cp in start as u32..=end as u32 {
                    match format4_glyph(font, sub, cp) {
                        0 => {}
                        g => _ = out.insert(cp, g as u32),
                    }
                }
            }
        }
        12 => {
            for g in 0..u32_at(font, sub + 12) as usize {
                let g = sub + 16 + 12 * g;
                let (start, end, first) =
                    (u32_at(font, g), u32_at(font, g + 4), u32_at(font, g + 8));
                out.extend((start..=end).map(|cp| (cp, first + cp - start)));
            }
        }
        other => panic!("unexpected cmap format {other}"),
    }
    out
}

/// SHA-256 (FIPS 180-4), to pin the committed fonts without a dependency.
fn sha256(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&(data.len() as u64 * 8).to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(block[4 * i..4 * i + 4].try_into().unwrap());
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            (hh, g, f, e, d, c, b, a) = (g, f, e, d.wrapping_add(t1), c, b, a, t1.wrapping_add(t2));
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *x = x.wrapping_add(y);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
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

/// The derived font's `cmap` is the upstream's with U+006D added, in every subtable.
#[test]
fn the_cmap_is_the_upstream_fonts_plus_m() {
    let upstream: &[u8] = include_bytes!("../../../../assets/fonts/codicon.upstream.ttf");
    assert_eq!(cmap_records(FONT), cmap_records(upstream), "same subtables");
    let m = glyphs(upstream).len() as u32; // the glyph the patch appends
    let (ours, theirs) = (unicode_subtables(FONT), unicode_subtables(upstream));
    assert_eq!(ours.len(), 4);
    for ((a, format), (b, _)) in ours.into_iter().zip(theirs) {
        let mut expected = mappings(upstream, b, format);
        assert_eq!(expected.insert('m' as u32, m), None, "upstream maps no 'm'");
        assert_eq!(
            mappings(FONT, a, format),
            expected,
            "format {format} subtable"
        );
    }
}

/// The committed fonts are the ones `assets/fonts/codicon.sha256` pins, which is what
/// `tools/patch-codicon.py` prints: the upstream it read and the font it wrote. fontTools is
/// not available to `cargo test`, so the checksum stands in for regenerating the font.
#[test]
fn the_committed_fonts_are_the_patch_scripts_input_and_output() {
    let pinned: BTreeMap<&str, &str> = include_str!("../../../../assets/fonts/codicon.sha256")
        .lines()
        .map(|line| {
            let (sum, name) = line.split_once("  ").expect("shasum format");
            (name, sum)
        })
        .collect();
    let upstream: &[u8] = include_bytes!("../../../../assets/fonts/codicon.upstream.ttf");
    assert_eq!(pinned.len(), 2);
    assert_eq!(pinned["codicon.upstream.ttf"], sha256(upstream));
    assert_eq!(pinned["codicon.ttf"], sha256(FONT));
}

#[test]
fn sha256_matches_the_standard_vectors() {
    assert_eq!(
        sha256(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        sha256(&[b'a'; 1_000]),
        "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3"
    );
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

/// CC-BY-4.0 §3(a)(1)(A)(iii): the notice keeps the licence's warranty disclaimer.
#[test]
fn the_font_notice_carries_the_warranty_disclaimer() {
    let notice = include_str!("../../../../assets/fonts/NOTICE.md");
    assert!(notice.contains("Section 5 -- Disclaimer of Warranties and Limitation of Liability."));
    assert!(notice.contains("THE LICENSOR OFFERS THE LICENSED MATERIAL AS-IS"));
    assert!(nv_icons::NOTICE.contains("without warranties"));
}

#[test]
fn symbol_kinds_have_their_codicons() {
    for name in [
        "symbol-function",
        "symbol-method",
        "symbol-constructor",
        "symbol-namespace",
        "symbol-null",
        "symbol-struct",
        "symbol-type-parameter",
    ] {
        assert!(Icon::by_name(name).is_some(), "{name}");
    }
    assert_eq!(
        Icon::by_name("symbol-method"),
        Icon::by_name("symbol-function")
    );
    assert_eq!(Icon::by_name("no-such-icon"), None);
}
