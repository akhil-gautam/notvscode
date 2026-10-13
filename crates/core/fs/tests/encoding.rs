use nv_fs::encoding::{
    EncodeError, StreamDecoder, decode, detect_bom, encode, guess, has_bom, info, resolve_for_open,
    supported,
};
use nv_fs::{FileMeta, FsError, ReadOptions, load, load_with, save};
use nv_text::{LineEnding, Rope};
use std::fs;

const ORDER: [&str; 49] = [
    "utf8",
    "utf8bom",
    "utf16le",
    "utf16be",
    "windows1252",
    "iso88591",
    "iso88593",
    "iso885915",
    "macroman",
    "cp437",
    "windows1256",
    "iso88596",
    "windows1257",
    "iso88594",
    "iso885914",
    "windows1250",
    "iso88592",
    "cp852",
    "windows1251",
    "cp866",
    "cp1125",
    "iso88595",
    "koi8r",
    "koi8u",
    "iso885913",
    "windows1253",
    "iso88597",
    "windows1255",
    "iso88598",
    "iso885910",
    "iso885916",
    "windows1254",
    "iso88599",
    "cp857",
    "windows1258",
    "gbk",
    "gb18030",
    "cp950",
    "big5hkscs",
    "shiftjis",
    "eucjp",
    "euckr",
    "windows874",
    "iso885911",
    "koi8ru",
    "koi8t",
    "gb2312",
    "cp865",
    "cp850",
];

const GUESSABLE: [&str; 20] = [
    "utf8",
    "utf16le",
    "utf16be",
    "windows1252",
    "windows1250",
    "iso88592",
    "windows1251",
    "cp866",
    "cp1125",
    "iso88595",
    "koi8r",
    "windows1253",
    "iso88597",
    "windows1255",
    "iso88598",
    "cp950",
    "shiftjis",
    "eucjp",
    "euckr",
    "gb2312",
];

#[test]
fn the_table_has_the_bundles_49_entries_in_order() {
    let all = supported();
    assert_eq!(all.len(), 49);
    let ids: Vec<&str> = all.iter().map(|e| e.id).collect();
    assert_eq!(ids, ORDER);
    let orders: Vec<u32> = all.iter().map(|e| e.order).collect();
    assert_eq!(orders, (1..=49).collect::<Vec<u32>>());
    let bom = info("utf8bom").unwrap();
    assert!(bom.encode_only);
    assert_eq!(bom.alias, Some("utf8"));
    assert_eq!(bom.label_short, "UTF-8 with BOM");
    assert_eq!(info("utf8").unwrap().alias, Some("utf8bom"));
    assert_eq!(info("windows1252").unwrap().label_short, "Windows 1252");
    assert_eq!(
        info("windows1252").unwrap().label_long,
        "Western (Windows 1252)"
    );
    let guessable: Vec<&str> = all
        .iter()
        .filter(|e| e.guessable_name.is_some())
        .map(|e| e.id)
        .collect();
    let mut want = GUESSABLE.to_vec();
    want.sort_by_key(|id| info(id).unwrap().order);
    assert_eq!(guessable, want);
    assert_eq!(all.iter().filter(|e| e.encode_only).count(), 1);
    assert!(info("nonsense").is_none());
}

#[test]
fn bom_detection() {
    assert_eq!(detect_bom(&[0xEF, 0xBB, 0xBF, 0x41]), Some(("utf8bom", 3)));
    assert_eq!(detect_bom(&[0xFF, 0xFE, 0x41, 0]), Some(("utf16le", 2)));
    assert_eq!(detect_bom(&[0xFE, 0xFF, 0, 0x41]), Some(("utf16be", 2)));
    assert_eq!(detect_bom(&[0xEF, 0xBB]), None);
    assert_eq!(detect_bom(b"A"), None);
    assert_eq!(
        resolve_for_open(&[0xEF, 0xBB, 0xBF, 0x41], "windows1252", false, &[]),
        ("utf8bom", 3)
    );
    assert!(has_bom("utf8bom") && has_bom("utf16le") && has_bom("utf16be"));
    assert!(!has_bom("utf8") && !has_bom("windows1252"));
}

fn single_byte(id: &str) -> bool {
    !matches!(
        id,
        "utf8"
            | "utf8bom"
            | "utf16le"
            | "utf16be"
            | "gbk"
            | "gb18030"
            | "cp950"
            | "big5hkscs"
            | "shiftjis"
            | "eucjp"
            | "euckr"
            | "gb2312"
    )
}

#[test]
fn every_table_round_trips() {
    for e in supported() {
        if single_byte(e.id) {
            let all: Vec<u8> = (0..=255).collect();
            let d = decode(&all, e.id).unwrap();
            let chars: Vec<char> = d.text.chars().collect();
            assert_eq!(chars.len(), 256, "{}", e.id);
            let mut defined = 0;
            for (b, c) in chars.iter().enumerate() {
                if *c == '\u{FFFD}' {
                    continue;
                }
                defined += 1;
                let bytes = encode(&c.to_string(), e.id).unwrap_or_else(|_| {
                    panic!("{}: U+{:04X} (byte {b:02X}) unencodable", e.id, *c as u32)
                });
                assert_eq!(bytes.len(), 1, "{}", e.id);
                assert_eq!(
                    decode(&bytes, e.id).unwrap().text,
                    c.to_string(),
                    "{} byte {b:02X}",
                    e.id
                );
            }
            // Every byte not decoding to U+FFFD was counted as defined; the others are the
            // replacements.
            assert_eq!(256 - defined, d.replacements, "{}", e.id);
        } else {
            let sample = match e.id {
                "gbk" | "gb18030" | "gb2312" => "A中文字符测试 ~",
                "cp950" | "big5hkscs" => "A中文字符測試 ~",
                "shiftjis" | "eucjp" => "Aひらがなカタカナ漢字 ~",
                "euckr" => "A한국어 텍스트 ~",
                _ => "A é € 日本 😀 ~",
            };
            let bytes = encode(sample, e.id).unwrap_or_else(|err| panic!("{}: {err}", e.id));
            let back = decode(&bytes, e.id).unwrap();
            assert_eq!(back.text, sample, "{}", e.id);
            assert_eq!(back.replacements, 0, "{}", e.id);
        }
    }
}

fn byte_to_char(id: &str, b: u8) -> char {
    decode(&[b], id).unwrap().text.chars().next().unwrap()
}

#[test]
fn the_eleven_hand_tables_differ_from_the_windows_superset_where_they_must() {
    let cases: [(&str, u8, u32); 14] = [
        ("iso88591", 0x80, 0x0080),
        ("iso88599", 0xD0, 0x011E),
        ("iso885911", 0xA1, 0x0E01),
        ("iso885911", 0x80, 0x0080),
        ("cp437", 0x80, 0x00C7),
        ("cp437", 0xB0, 0x2591),
        ("cp850", 0xD5, 0x0131),
        ("cp852", 0xD0, 0x0111),
        ("cp857", 0xD0, 0x00BA),
        ("cp865", 0x9B, 0x00F8),
        ("cp1125", 0xF2, 0x0490),
        ("koi8ru", 0xAE, 0x045E),
        ("koi8t", 0x80, 0x049B),
        // The windows superset puts a euro sign here; ISO 8859-1 must not.
        ("windows1252", 0x80, 0x20AC),
    ];
    for (id, byte, want) in cases {
        assert_eq!(byte_to_char(id, byte) as u32, want, "{id} {byte:02X}");
    }
    // Undefined positions are replacements, not C1 controls.
    assert_eq!(byte_to_char("iso885911", 0xDB), '\u{FFFD}');
    let d = decode(&[0xDB], "iso885911").unwrap();
    assert_eq!(d.replacements, 1);
}

#[test]
fn unmappable_characters_are_reported_not_dropped() {
    let err = encode("日本", "windows1252").unwrap_err();
    assert_eq!(
        err,
        EncodeError {
            unmappable: vec![0, 1],
            count: 2
        }
    );
    let err = encode("a日b😀c", "iso88591").unwrap_err();
    assert_eq!(err.unmappable, vec![1, 3]);
    let err = encode("aé日", "shiftjis").unwrap_err();
    assert_eq!(err.unmappable, vec![1]);
    assert!(encode("ab", "nonsense").is_err());
}

// Enough Japanese for the detector to be sure.
const JA: &str = "吾輩は猫である。名前はまだ無い。どこで生れたかとんと見当がつかぬ。何でも薄暗いじめじめした所でニャーニャー泣いていた事だけは記憶している。吾輩はここで始めて人間というものを見た。";

#[test]
fn guess_returns_a_candidate_only() {
    let sjis = encode(JA, "shiftjis").unwrap();
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert_eq!(guess(&sjis, &s(&["shiftjis", "eucjp"])), Some("shiftjis"));
    // The bundle's `cur` answers the one candidate that reads the bytes and writes them back
    // unchanged when the guess is not among the candidates.
    assert_eq!(guess(&sjis, &s(&["windows1251"])), Some("windows1251"));
    // Two such candidates answer none; so does one that loses a byte (windows-1252 has no
    // 0x81).
    assert_eq!(
        guess(&sjis, &s(&["windows1251", "iso88595"])),
        None,
        "two candidates round-trip"
    );
    assert_eq!(guess(&sjis, &s(&["windows1252"])), None);
    assert_eq!(guess(&sjis, &[]), Some("shiftjis"));
    // Only guessable names count: an unknown or non-guessable candidate list means all.
    assert_eq!(guess(&sjis, &s(&["koi8u"])), Some("shiftjis"));
    let euc = encode(JA, "eucjp").unwrap();
    assert_eq!(guess(&euc, &s(&["shiftjis", "eucjp"])), Some("eucjp"));
    let utf8 = "naïve café — 日本語".as_bytes();
    assert_eq!(guess(utf8, &[]), Some("utf8"));
    assert_eq!(guess(b"plain ascii", &[]), None);
    assert_eq!(guess(utf8, &s(&["windows1252"])), None);
    let cyr = encode(
        "Привет, мир! Это проверка определения кодировки текста.",
        "windows1251",
    )
    .unwrap();
    assert_eq!(
        guess(&cyr, &s(&["windows1251", "shiftjis"])),
        Some("windows1251")
    );
}

#[test]
fn invalid_utf8_decodes_with_replacements_and_reports_the_count() {
    let d = decode(b"a\xFFb\xE2\x82c\xC0", "utf8").unwrap();
    assert_eq!(d.text, "a\u{FFFD}b\u{FFFD}c\u{FFFD}");
    assert_eq!(d.replacements, 3);
    assert_eq!(decode("ok é".as_bytes(), "utf8").unwrap().replacements, 0);
    assert!(decode(b"x", "nonsense").is_none());
    // A real U+FFFD in the file is text, not a replacement.
    assert_eq!(
        decode("\u{FFFD}".as_bytes(), "utf8").unwrap().replacements,
        0
    );
}

#[test]
fn the_bom_is_not_part_of_the_text_and_save_writes_it_back_for_utf8bom() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f.txt");
    fs::write(&path, [&[0xEF, 0xBB, 0xBF][..], b"hi\n"].concat()).unwrap();
    let l = load(&path).unwrap();
    assert_eq!(l.rope.to_string(), "hi\n");
    assert_eq!(l.meta.encoding, "utf8bom");
    save(&path, &Rope::from_str("hi!\n"), &l.meta).unwrap();
    assert_eq!(
        fs::read(&path).unwrap(),
        [&[0xEF, 0xBB, 0xBF][..], b"hi!\n"].concat()
    );

    // UTF-16 with a BOM: the BOM is dropped from the text and written back.
    let utf16: Vec<u8> = [&[0xFF, 0xFE][..], &encode("hé\n", "utf16le").unwrap()].concat();
    fs::write(&path, &utf16).unwrap();
    let l = load(&path).unwrap();
    assert_eq!(
        (l.rope.to_string().as_str(), l.meta.encoding),
        ("hé\n", "utf16le")
    );
    save(&path, &l.rope, &l.meta).unwrap();
    assert_eq!(fs::read(&path).unwrap(), utf16);
    // UTF-16 without a BOM is found by its NUL pattern.
    fs::write(&path, &utf16[2..]).unwrap();
    assert_eq!(load(&path).unwrap().meta.encoding, "utf16le");
}

#[test]
fn any_bytes_decode_without_panicking() {
    let mut bytes: Vec<u8> = (0..=255).collect();
    bytes.extend((0..=255u8).rev());
    bytes.extend_from_slice(&[0xE2, 0x82, 0xD8, 0x00, 0xDC, 0x00, 0xFF]);
    for e in supported() {
        let d = decode(&bytes, e.id).unwrap();
        // Decoding in two uneven pieces gives the same text.
        let mut dec = StreamDecoder::new(e.id).unwrap();
        let mut out = String::new();
        for (i, piece) in bytes.chunks(7).enumerate() {
            dec.decode(piece, (i + 1) * 7 >= bytes.len(), &mut out);
        }
        assert_eq!(out, d.text, "{}", e.id);
        assert_eq!(dec.replacements(), d.replacements, "{}", e.id);
        let _ = guess(&bytes, &[]);
    }
}

#[test]
fn files_open_in_the_configured_encoding_unless_a_bom_or_a_guess_says_otherwise() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f.txt");
    fs::write(&path, b"caf\xE9\n").unwrap();
    let opts = |configured, auto_guess| ReadOptions {
        explicit: None,
        configured,
        auto_guess,
        candidates: &[],
    };
    let l = load_with(&path, &opts("windows1252", false), &mut |_| {}).unwrap();
    assert_eq!(
        (l.rope.to_string().as_str(), l.meta.encoding),
        ("café\n", "windows1252")
    );
    assert!(!l.meta.read_only);
    let l = load_with(&path, &opts("utf8", false), &mut |_| {}).unwrap();
    assert_eq!(l.rope.to_string(), "caf\u{FFFD}\n");
    assert!(l.meta.read_only);
    // An explicit choice wins over a BOM, but utf8 over a UTF-8 BOM keeps the BOM.
    fs::write(&path, [&[0xEF, 0xBB, 0xBF][..], b"x"].concat()).unwrap();
    let explicit = ReadOptions {
        explicit: Some("utf8"),
        ..ReadOptions::default()
    };
    let l = load_with(&path, &explicit, &mut |_| {}).unwrap();
    assert_eq!(
        (l.rope.to_string().as_str(), l.meta.encoding),
        ("x", "utf8bom")
    );
    let explicit = ReadOptions {
        explicit: Some("windows1252"),
        ..ReadOptions::default()
    };
    let l = load_with(&path, &explicit, &mut |_| {}).unwrap();
    assert_eq!(l.meta.encoding, "windows1252");
    assert_eq!(l.rope.to_string(), "\u{EF}\u{BB}\u{BF}x");
    // `files.encoding: utf8bom` reads a file without a BOM as utf8.
    fs::write(&path, b"x").unwrap();
    assert_eq!(
        load_with(&path, &opts("utf8bom", false), &mut |_| {})
            .unwrap()
            .meta
            .encoding,
        "utf8"
    );
}

#[test]
fn saving_in_an_encoding_writes_its_bytes_and_refuses_what_it_cannot_hold() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f.txt");
    let mut meta = FileMeta::new_utf8(LineEnding::Lf);
    meta.encoding = "windows1252";
    save(&path, &Rope::from_str("café €\n"), &meta).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"caf\xE9 \x80\n");
    let before = fs::read(&path).unwrap();
    let err = save(&path, &Rope::from_str("日本\n"), &meta).unwrap_err();
    match err {
        FsError::Unencodable { source, .. } => assert_eq!(source.unmappable, vec![0, 1]),
        other => panic!("{other:?}"),
    }
    assert_eq!(fs::read(&path).unwrap(), before, "nothing was written");
    // Large text goes through in chunks.
    let big = "é日".repeat(200_000);
    meta.encoding = "shiftjis";
    let err = save(&path, &Rope::from_str(&big.replace('é', "e")), &meta);
    assert!(err.is_ok());
    assert_eq!(fs::read(&path).unwrap().len(), 200_000 * 3);
}

// The code pages that follow iconv-lite rather than WHATWG (`encoding_rs`): spot values from
// the bundle's own tables (@vscode/iconv-lite-umd), where the two differ.
#[test]
fn the_code_pages_follow_iconv_lite_where_encoding_rs_differs() {
    let at = |id: &str, byte: u8| decode(&[byte], id).unwrap();
    // KOI8-U 0xAE and 0xBE are box drawing in iconv-lite, not the Ukrainian letter.
    assert_eq!(at("koi8u", 0xAE).text, "\u{255D}");
    assert_eq!(at("koi8u", 0xBE).text, "\u{256C}");
    // Mac Roman: 0xDB is the currency sign, 0xBD the ohm sign, 0xF0 is undefined.
    assert_eq!(at("macroman", 0xDB).text, "\u{A4}");
    assert_eq!(at("macroman", 0xBD).text, "\u{2126}");
    assert_eq!(at("macroman", 0xF0).text, "\u{FFFD}");
    assert_eq!(at("macroman", 0xF0).replacements, 1);
    // The windows code pages leave their holes undefined (WHATWG fills them with C1
    // controls): U+FFFD, and nothing encodes to them.
    for (id, byte) in [
        ("windows1252", 0x81),
        ("windows1252", 0x9D),
        ("windows1251", 0x98),
        ("windows1253", 0xAA),
        ("windows874", 0xDB),
        ("windows1257", 0xA1),
    ] {
        let d = at(id, byte);
        assert_eq!(
            (d.text.as_str(), d.replacements),
            ("\u{FFFD}", 1),
            "{id} {byte:#x}"
        );
        assert!(encode("\u{81}", id).is_err(), "{id} has no byte for U+0081");
    }
    // Hebrew 0xCA is the masora circle there.
    assert_eq!(at("windows1255", 0xCA).text, "\u{5BA}");
    // The common ones still round trip.
    for id in [
        "windows1250",
        "windows1251",
        "windows1252",
        "koi8u",
        "macroman",
    ] {
        let text = "caf\u{E9}";
        if let Ok(bytes) = encode(text, id) {
            assert_eq!(decode(&bytes, id).unwrap().text, text, "{id}");
        }
    }
}

/// UTF-8 text the guess window cuts in the middle of a character is still UTF-8: the open
/// path, and the picker's "Guessed from content" row, which reads the head separately.
#[test]
fn a_utf8_file_larger_than_the_guess_window_is_guessed_utf8_whatever_the_cut() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.txt");
    let window = nv_fs::encoding::GUESS_BYTES;
    // A 3-byte character (CJK) and a 4-byte one (emoji), cut after 0, 1, 2 (and 3) bytes.
    for unit in ["日本語の文章です。", "😀🎉🚀"] {
        for prefix in 0..4usize {
            let mut text = "a".repeat(prefix);
            while text.len() < window + 3000 {
                text.push_str(unit);
            }
            fs::write(&path, &text).unwrap();
            let cut = (window - prefix) % unit.chars().next().unwrap().len_utf8();
            let opts = ReadOptions {
                auto_guess: true,
                ..ReadOptions::default()
            };
            let l = load_with(&path, &opts, &mut |_| {}).unwrap();
            assert_eq!(
                (l.meta.encoding, l.meta.replacements),
                ("utf8", 0),
                "{unit:?} prefix {prefix} (cut {cut} bytes into a character)"
            );
            assert_eq!(l.rope.to_string(), text);
            let head = nv_fs::encoding::read_head(&path).unwrap();
            assert_eq!(
                guess(&head, &[]),
                Some("utf8"),
                "the picker's row: {unit:?} {prefix}"
            );
        }
    }
}

#[test]
fn encode_for_save_writes_what_a_save_writes_and_refuses_what_it_cannot_hold() {
    use nv_fs::encode_for_save;
    assert_eq!(
        encode_for_save("caf\u{E9} \u{20AC}\n", "windows1252").unwrap(),
        b"caf\xE9 \x80\n"
    );
    assert_eq!(
        encode_for_save("a\n", "utf8bom").unwrap(),
        b"\xEF\xBB\xBFa\n"
    );
    assert_eq!(encode_for_save("a", "utf16le").unwrap(), b"\xFF\xFEa\x00");
    // A character the encoding has no byte for is an error, not a replacement.
    assert!(encode_for_save("\u{65E5}\u{672C}\n", "windows1252").is_err());
    // The same bytes as a save of the same text.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f.txt");
    let mut meta = FileMeta::new_utf8(LineEnding::Lf);
    meta.encoding = "utf16le";
    save(&path, &Rope::from_str("h\u{E9}llo\n"), &meta).unwrap();
    assert_eq!(
        fs::read(&path).unwrap(),
        encode_for_save("h\u{E9}llo\n", "utf16le").unwrap()
    );
}
