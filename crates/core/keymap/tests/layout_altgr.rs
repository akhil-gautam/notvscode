//! The ISO key and the AltGr layers of `MacLinuxKeyboardMapper`.
use nv_keymap::{KeyboardLayout, MAC_KEY_CODES, parse_key_sequence};

fn altgr(layout: &KeyboardLayout, key: &str, shift: bool) -> Vec<String> {
    layout
        .alt_gr_chords(key, shift)
        .iter()
        .map(ToString::to_string)
        .collect()
}

#[test]
fn german_altgr_l_types_at_and_ctrl_alt_l_resolves_to_shift_2() {
    let de = KeyboardLayout::from_rows4(&[("l", ["l", "L", "@", ""])]);
    assert_eq!(altgr(&de, "l", false), ["shift+2"]);
}

#[test]
fn a_with_shift_alt_gr_character_resolves_with_ctrl_shift_alt() {
    let de = KeyboardLayout::from_rows4(&[("l", ["l", "L", "", "|"])]);
    assert_eq!(altgr(&de, "l", true), ["shift+\\"]);
    // The unshifted AltGr layer of that key is empty.
    assert!(altgr(&de, "l", false).is_empty());
}

#[test]
fn a_layer_character_with_no_us_key_registers_nothing() {
    let g = KeyboardLayout::from_rows4(&[("l", ["l", "L", "\u{3a9}", "\u{20ac}"])]);
    assert!(altgr(&g, "l", false).is_empty());
    assert!(altgr(&g, "l", true).is_empty());
}

#[test]
fn layer_characters_equal_to_value_or_shift_are_skipped() {
    let same_shift = KeyboardLayout::from_rows4(&[("l", ["l", "L", "L", ""])]);
    assert!(altgr(&same_shift, "l", false).is_empty());
    let same_value = KeyboardLayout::from_rows4(&[("l", ["l", "L", "l", ""])]);
    assert!(altgr(&same_value, "l", false).is_empty());
    // withShiftAltGr equal to withAltGr, withShift or value.
    let dup = KeyboardLayout::from_rows4(&[("l", ["l", "L", "@", "@"])]);
    assert!(altgr(&dup, "l", true).is_empty());
    assert_eq!(altgr(&dup, "l", false), ["shift+2"]);
}

#[test]
fn altgr_registrations_win_over_later_passes() {
    // The AltGr target is registered first; `chords` still answers ctrl+alt+l after it.
    let de = KeyboardLayout::from_rows4(&[("l", ["l", "L", "@", ""])]);
    assert_eq!(altgr(&de, "l", false), ["shift+2"]);
    let plain: Vec<String> = de
        .chords("l", false, true, true, false)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(plain, ["ctrl+alt+l"]);
    // A key that is not a digit or a letter keeps the first registration: AltGr `[` on a key
    // whose shift layer is also `{` does not let `{` replace it.
    let k = KeyboardLayout::from_rows4(&[("5", ["5", "%", "[", ""])]);
    assert_eq!(altgr(&k, "5", false), ["["]);
}

#[test]
fn existing_azerty_and_german_results_are_unchanged() {
    let fr = KeyboardLayout::from_rows(&[("1", "&", "1"), ("2", "\u{e9}", "2")]);
    let c = |l: &KeyboardLayout, key: &str| -> Vec<String> {
        l.chords(key, false, false, false, true)
            .iter()
            .map(ToString::to_string)
            .collect()
    };
    assert_eq!(c(&fr, "&"), ["cmd+1", "shift+cmd+7"]);
    assert_eq!(c(&fr, "1"), ["shift+cmd+1", "cmd+1"]);
    let de = KeyboardLayout::from_rows(&[("7", "7", "/"), ("/", "-", "_")]);
    assert_eq!(c(&de, "/")[0], "shift+cmd+7");
    assert_eq!(c(&KeyboardLayout::us(), "{"), ["shift+cmd+["]);
    // No AltGr layers read: nothing is prepended.
    assert!(altgr(&fr, "&", false).is_empty());
}

#[test]
fn intl_backslash_parses_in_both_spellings() {
    let a = parse_key_sequence("[IntlBackslash]").unwrap();
    let b = parse_key_sequence("oem_102").unwrap();
    assert_eq!(a, b);
    assert_eq!(a[0].mac_label(), "IntlBackslash");
    let c = parse_key_sequence("cmd+[IntlBackslash]").unwrap();
    assert!(c[0].cmd);
    assert_eq!(c[0].key, a[0].key);
}

#[test]
fn an_iso_row_for_code_10_maps_through_us_key_for() {
    let uk = KeyboardLayout::from_rows4(&[("IntlBackslash", ["<", ">", "", ""])]);
    let chords: Vec<String> = uk
        .chords("<", false, false, false, true)
        .iter()
        .map(ToString::to_string)
        .collect();
    // `<` is shift+`,` on US; the scan-code spelling follows, so `[IntlBackslash]` binds it.
    assert_eq!(chords, ["shift+cmd+,", "cmd+intlbackslash"]);
}

#[test]
fn the_key_table_has_48_keys_with_the_iso_section_at_code_10() {
    assert_eq!(MAC_KEY_CODES.len(), 48);
    assert!(MAC_KEY_CODES.contains(&(10, "IntlBackslash")));
    assert_eq!(KeyboardLayout::us().keys().len(), 48);
}
