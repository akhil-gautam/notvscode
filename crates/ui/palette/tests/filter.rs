// Highlight ranges are compared as lists; a one-range list is not a range.
#![allow(clippy::single_range_in_vec_init)]
use nv_palette::{
    PaletteItem, filter, filter_suggested, keycaps, list_max_height, separators, widget_frame,
};

fn item(id: &'static str, label: &str) -> PaletteItem {
    PaletteItem {
        id,
        label: label.to_string(),
        category: label.split_once(": ").map(|(c, _)| match c {
            "Developer" => "Developer",
            _ => "Other",
        }),
        keybinding: None,
    }
}

fn items() -> Vec<PaletteItem> {
    vec![
        item("a", "View: Toggle Primary Side Bar Visibility"),
        item("b", "View: Toggle Panel Visibility"),
        item("c", "Application: Quit"),
        item("d", "Show All Commands"),
    ]
}

fn ids(items: &[PaletteItem], query: &str, recent: &[&str]) -> Vec<&'static str> {
    filter(query, items, recent)
        .iter()
        .map(|m| items[m.ix].id)
        .collect()
}

#[test]
fn an_empty_query_lists_everything_by_label() {
    assert_eq!(ids(&items(), "", &[]), ["c", "d", "b", "a"]);
    assert_eq!(ids(&items(), "   ", &[]), ["c", "d", "b", "a"]);
}

#[test]
fn a_contiguous_substring_wins_and_is_highlighted() {
    let items = items();
    let m = filter("toggle panel", &items, &[]);
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].highlights, [6..18]);
    // Case-insensitive.
    assert_eq!(ids(&items, "QUIT", &[]), ["c"]);
}

#[test]
fn otherwise_the_query_matches_word_starts() {
    // VS Code `matchesWords`: each char continues the current word or starts a later one.
    let items = items();
    let m = filter("tsb", &items, &[]);
    assert_eq!(m.len(), 1);
    assert_eq!(items[m[0].ix].id, "a");
    assert_eq!(m[0].highlights, [6..7, 21..22, 26..27]);
    // Not a fuzzy scorer: letters inside a word do not start a match.
    assert!(filter("oggle", &items, &[]).len() == 2);
    assert!(filter("tgl", &items, &[]).is_empty());
    assert!(filter("zzzzqqqq", &items, &[]).is_empty());
}

#[test]
fn a_query_equal_to_the_command_id_matches() {
    let items = vec![item("workbench.action.quit", "Application: Quit")];
    assert_eq!(filter("workbench.action.quit", &items, &[]).len(), 1);
}

#[test]
fn recently_used_commands_come_first_in_their_own_group() {
    let items = items();
    let m = filter("", &items, &["b", "a"]);
    let order: Vec<_> = m.iter().map(|m| items[m.ix].id).collect();
    assert_eq!(order, ["b", "a", "c", "d"]);
    assert_eq!(
        separators(&m),
        [Some("recently used"), None, Some("other commands"), None]
    );
    assert_eq!(separators(&filter("", &items, &[])), [None; 4]);
}

#[test]
fn commonly_used_commands_follow_the_recent_ones() {
    // VS Code `commandPaletteSuggestedCommandIds`: a recent command stays in its group.
    let items = items();
    let m = filter_suggested("", &items, &["b"], &["d", "b"]);
    let order: Vec<_> = m.iter().map(|m| items[m.ix].id).collect();
    assert_eq!(order, ["b", "d", "c", "a"]);
    assert_eq!(
        separators(&m),
        [
            Some("recently used"),
            Some("commonly used"),
            Some("other commands"),
            None
        ]
    );
    let m = filter_suggested("", &items, &[], &["c"]);
    assert_eq!(
        separators(&m),
        [Some("commonly used"), Some("other commands"), None, None]
    );
}

#[test]
fn developer_commands_sort_last_and_duplicate_labels_show_their_ids() {
    let items = vec![
        item("x", "Developer: Inspect"),
        item("y", "Zoom: Reset"),
        item("z1", "Same"),
        item("z2", "Same"),
    ];
    let m = filter("", &items, &[]);
    let order: Vec<_> = m.iter().map(|m| items[m.ix].id).collect();
    assert_eq!(order, ["z1", "z2", "y", "x"]);
    let shown: Vec<_> = m.iter().map(|m| m.show_id).collect();
    assert_eq!(shown, [true, true, false, false]);
}

#[test]
fn unicode_queries_do_not_panic() {
    let _ = filter("日本語🎉", &items(), &[]);
    let _ = filter("é", &[item("e", "Café: é")], &[]);
    assert_eq!(filter("é", &[item("e", "Café")], &[])[0].highlights, [3..5]);
}

#[test]
fn separators_match_each_other() {
    // VS Code `charactersMatch`: any word separator matches any other.
    let items: Vec<PaletteItem> = ["Toggle!", "Git: Stage", "a$b", "'quoted'", "^start"]
        .iter()
        .map(|s| item("x", s))
        .collect();
    let labels = |q: &str| -> Vec<String> {
        filter(q, &items, &[])
            .iter()
            .map(|m| items[m.ix].label.clone())
            .collect()
    };
    assert_eq!(labels("!"), ["'quoted'", "Git: Stage", "Toggle!"]);
    assert_eq!(labels("$"), ["a$b"]);
    assert_eq!(labels("^st"), ["^start"]);
}

#[test]
fn keybinding_labels_split_into_caps() {
    assert_eq!(keycaps("⇧⌘P"), [vec!["⇧", "⌘", "P"]]);
    assert_eq!(keycaps("⌘K ⌘S"), [vec!["⌘", "K"], vec!["⌘", "S"]]);
    assert_eq!(keycaps("F1"), [vec!["F1"]]);
    assert_eq!(keycaps("⌃⇧⌥⌘←"), [vec!["⌃", "⇧", "⌥", "⌘", "←"]]);
}

#[test]
fn the_widget_is_sized_like_vs_code() {
    assert_eq!(widget_frame(1440.), (420., 600.));
    assert_eq!(widget_frame(800.), (152., 496.));
    // floor(900 * .4 / 44) * 44 + 6.
    assert_eq!(list_max_height(900.), 358.);
}
