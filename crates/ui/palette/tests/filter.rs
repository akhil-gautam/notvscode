use nucleo_matcher::{Config, Matcher};
use nv_palette::{PaletteItem, filter};

fn items() -> Vec<PaletteItem> {
    [
        "View: Toggle Primary Side Bar Visibility",
        "View: Toggle Panel Visibility",
        "Application: Quit",
        "Show All Commands",
    ]
    .iter()
    .enumerate()
    .map(|(i, s)| PaletteItem {
        id: ["a", "b", "c", "d"][i],
        label: s.to_string(),
        keybinding: None,
    })
    .collect()
}

#[test]
fn empty_query_returns_all_in_order() {
    let mut m = Matcher::new(Config::DEFAULT);
    assert_eq!(filter(&mut m, "", &items()), vec![0, 1, 2, 3]);
    assert_eq!(filter(&mut m, "   ", &items()), vec![0, 1, 2, 3]);
}

#[test]
fn fuzzy_subsequence_matches_and_ranks() {
    let mut m = Matcher::new(Config::DEFAULT);
    let r = filter(&mut m, "tsb", &items());
    assert_eq!(r.first(), Some(&0), "Toggle Side Bar ranks first: {r:?}");
    let r = filter(&mut m, "panel", &items());
    assert_eq!(r, vec![1]);
}

#[test]
fn case_insensitive_and_no_match_is_empty() {
    let mut m = Matcher::new(Config::DEFAULT);
    assert_eq!(filter(&mut m, "QUIT", &items()), vec![2]);
    assert!(filter(&mut m, "zzzzqqqq", &items()).is_empty());
}

#[test]
fn unicode_query_does_not_panic() {
    let mut m = Matcher::new(Config::DEFAULT);
    let _ = filter(&mut m, "日本語🎉", &items());
    let _ = filter(&mut m, "é", &items());
}

#[test]
fn query_operators_are_literal_characters() {
    let items: Vec<PaletteItem> = ["Toggle!", "Git: Stage", "a$b", "'quoted'", "^start"]
        .iter()
        .map(|s| PaletteItem {
            id: "x",
            label: s.to_string(),
            keybinding: None,
        })
        .collect();
    let mut m = Matcher::new(Config::DEFAULT);
    // nucleo's parse syntax would make `!git` "not git" and `^start` an anchor.
    assert_eq!(filter(&mut m, "!", &items), vec![0]);
    assert!(filter(&mut m, "!git", &items).is_empty());
    assert_eq!(filter(&mut m, "$", &items), vec![2]);
    assert_eq!(filter(&mut m, "'quo", &items), vec![3]);
    assert_eq!(filter(&mut m, "^st", &items), vec![4]);
}
