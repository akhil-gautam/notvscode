mod common;

use nv_keymap::{KeyChord, Keymap, Layer, WhenExpr, parse_key_sequence};
use proptest::prelude::*;
use serde_json::{Value, json};

const KEY_TOKENS: &[&str] = &[
    "ctrl", "cmd", "alt", "shift", "+", "-", "space", "f1", "f2", "f19", "enter", "escape", "tab",
    "[", "]", ";", "'", ",", ".", "/", "\\", "`", "a", "z", "0", "9", "é", "日", "😀", " ", "\t",
];

const WHEN_TOKENS: &[&str] = &[
    "a",
    "z",
    "editorTextFocus",
    "in",
    "&&",
    "||",
    "!",
    "==",
    "!=",
    "=~",
    "(",
    ")",
    ",",
    ".",
    "-",
    "_",
    "0",
    "9",
    "'",
    "\"",
    "/",
    "\\",
    " ",
    "é",
    "😀",
];

fn token_string(
    tokens: &'static [&'static str],
    max_tokens: usize,
) -> impl Strategy<Value = String> {
    proptest::collection::vec(proptest::sample::select(tokens.to_vec()), 0..max_tokens)
        .prop_map(|parts| parts.concat())
}

proptest! {
    #![proptest_config(common::config("parse_key_sequence_never_panics", 256))]

    #[test]
    fn parse_key_sequence_never_panics(s in token_string(KEY_TOKENS, 48)) {
        let first = parse_key_sequence(&s);
        let second = parse_key_sequence(&s);
        prop_assert_eq!(&first, &second);
        if let Ok(chords) = first {
            prop_assert!(!chords.is_empty());
            for chord in &chords {
                prop_assert!(!chord.key.is_empty(), "empty key in {s:?}");
            }
        }
    }
}

proptest! {
    #![proptest_config(common::config("when_parse_never_panics", 256))]

    #[test]
    fn when_parse_never_panics(s in token_string(WHEN_TOKENS, 64)) {
        let first = WhenExpr::parse(&s);
        let second = WhenExpr::parse(&s);
        prop_assert_eq!(first.is_ok(), second.is_ok());
        if let (Ok(a), Ok(b)) = (first, second) {
            prop_assert_eq!(&format!("{a:?}"), &format!("{b:?}"));
        }
    }
}

fn json_scalar() -> impl Strategy<Value = Value> {
    prop_oneof![
        Just(Value::Null),
        Just(json!(0)),
        Just(json!(42)),
        Just(json!(true)),
        Just(json!(false)),
        Just(json!([])),
        Just(json!({})),
        Just(json!("cmd+p")),
        Just(json!("")),
        Just(json!(["a"])),
        Just(json!({"x": 1})),
        Just(json!("when.key")),
        Just(json!("ctrl+")),
        Just(json!("!editorTextFocus")),
        Just(json!("-")),
    ]
}

fn json_entry() -> impl Strategy<Value = Value> {
    let fields = proptest::collection::vec(
        (
            prop_oneof![Just("key"), Just("command"), Just("when"), Just("args")],
            json_scalar(),
        ),
        0..5,
    );
    fields.prop_map(|pairs| {
        let mut obj = serde_json::Map::new();
        for (k, v) in pairs {
            obj.insert(k.to_string(), v);
        }
        Value::Object(obj)
    })
}

fn byte_soup() -> impl Strategy<Value = String> {
    proptest::collection::vec(
        prop_oneof![
            4 => 0u8..128,
            3 => proptest::sample::select(b"[]{},:\"\\-+ abcdefghijkmnp0123456789\n\t".to_vec()),
            1 => any::<u8>(),
        ],
        0..1500,
    )
    .prop_map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

fn next_char_boundary(s: &str, mut p: usize) -> usize {
    p = p.min(s.len());
    while !s.is_char_boundary(p) {
        p -= 1;
    }
    match s[p..].chars().next() {
        Some(c) => p + c.len_utf8(),
        None => p,
    }
}

fn apply_char_mutation(s: &mut String, raw_pos: usize, kind: u8, replacement: char) {
    let start = next_char_boundary(s, raw_pos);
    let end = s[start..]
        .chars()
        .next()
        .map(|c| start + c.len_utf8())
        .unwrap_or(start);
    match kind % 3 {
        0 if start < s.len() => {
            s.replace_range(start..end, &replacement.to_string());
        }
        1 if start < s.len() => {
            s.replace_range(start..end, "");
        }
        _ => {
            s.insert(start, replacement);
        }
    }
}

proptest! {
    #![proptest_config(common::config_capped("load_layer_survives_garbage", 16, 256))]

    #[test]
    fn load_layer_survives_garbage(input in prop_oneof![2 => byte_soup(), 2 => proptest::collection::vec(json_entry(), 0..12).prop_map(|v| Value::Array(v).to_string()), 3 => (proptest::collection::vec(0usize..1_000_000, 200), proptest::collection::vec((0u8..3, any::<char>()), 200)).prop_map(|(pos, muts)| {
        let mut base = Keymap::default_macos_json().to_string();
        for (i, (p, (_, ch))) in pos.iter().zip(muts.iter()).enumerate() {
            apply_char_mutation(&mut base, *p, (i as u8) % 3, *ch);
        }
        base
    })]) {
        let mut km = Keymap::new();
        for layer in [Layer::Default, Layer::User] {
            let report: nv_keymap::LoadReport = km.load_layer(layer, &input, &|_| true);
            let _ = (report.loaded, report.removed, report.dropped_unregistered, report.dropped_invalid);
        }
    }
}

#[test]
fn unmutated_default_loads_with_no_invalid_entries() {
    let mut km = Keymap::new();
    let report = km.load_layer(Layer::Default, Keymap::default_macos_json(), &|_| true);
    assert_eq!(report.dropped_invalid, 0);
    assert_eq!(report.dropped_unregistered, 0);
    assert!(report.loaded > 1000, "loaded {}", report.loaded);
}

#[test]
fn configs_persist_into_one_crate_regressions_dir_and_bound_shrink() {
    for name in ["a", "b"] {
        let cfg = common::config(name, 256);
        assert_eq!(cfg.max_shrink_time, common::MAX_SHRINK_TIME_MS);
        assert!(cfg.max_shrink_iters > 0);
        assert!(cfg.max_shrink_iters <= common::MAX_SHRINK_ITERS);
        let fmt = format!("{:?}", cfg.failure_persistence);
        assert!(fmt.contains(common::REGRESSIONS_DIR), "{fmt}");
    }
    assert_eq!(
        common::failure_file("a"),
        format!("{}/a.txt", common::REGRESSIONS_DIR)
    );
}

proptest! {
    #![proptest_config(common::config("valid_chords_roundtrip", 256))]

    #[test]
    fn valid_chords_roundtrip(chords in proptest::collection::vec(
        (
            (any::<bool>(), any::<bool>(), any::<bool>(), any::<bool>()),
            proptest::sample::select(vec![
                "p", "escape", "[", "f1", "f19", "space", "enter", "tab", "a", "z", "0", "9", "]",
                ";", "'", ",", ".", "/", "\\", "`", "up", "down", "left", "right", "delete",
                "pageup", "pagedown", "backspace", "-",
            ]),
        ),
        1..5,
    )) {
        let expected: Vec<KeyChord> = chords
            .into_iter()
            .map(|((ctrl, alt, shift, cmd), key)| KeyChord {
                ctrl,
                alt,
                shift,
                cmd,
                key: key.to_string(),
            })
            .collect();
        let formatted = expected.iter().map(ToString::to_string).collect::<Vec<_>>().join(" ");
        let parsed = parse_key_sequence(&formatted).expect("formatted valid chords parse");
        prop_assert_eq!(parsed, expected);
    }
}
