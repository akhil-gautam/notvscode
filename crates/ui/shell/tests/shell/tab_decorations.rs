//! What a tab shows besides its name: the values of the files text editor model's
//! decoration provider and the tab tooltip.
use nv_shell::tab_decorations::{Badge, TabDecoration, decoration_for, tab_tooltip};

#[test]
fn neither_deleted_nor_read_only_is_no_decoration() {
    assert_eq!(decoration_for(false, false), TabDecoration::default());
}

#[test]
fn deleted_is_struck_through_in_the_error_colour() {
    assert_eq!(
        decoration_for(true, false),
        TabDecoration {
            color: Some("list.errorForeground"),
            strikethrough: true,
            badge: None,
            tooltip: Some("Deleted".into()),
        }
    );
}

#[test]
fn read_only_has_the_small_lock_and_no_colour() {
    assert_eq!(
        decoration_for(false, true),
        TabDecoration {
            color: None,
            strikethrough: false,
            badge: Some(Badge::Icon("lock-small")),
            tooltip: Some("Read-only".into()),
        }
    );
}

#[test]
fn deleted_and_read_only_say_both() {
    assert_eq!(
        decoration_for(true, true),
        TabDecoration {
            color: Some("list.errorForeground"),
            strikethrough: true,
            badge: Some(Badge::Icon("lock-small")),
            tooltip: Some("Deleted, Read-only".into()),
        }
    );
}

#[test]
fn the_tooltip_joins_title_and_decoration_with_a_bullet() {
    let d = decoration_for(true, false);
    assert_eq!(
        tab_tooltip("/w/a.txt", Some(&d)),
        "/w/a.txt \u{2022} Deleted"
    );
    assert_eq!(tab_tooltip("/w/a.txt", None), "/w/a.txt");
}

// ---- merging (`DecorationsService.asDecoration`) and the providers ----

use nv_scm::RepoState;
use nv_scm::status::{Resource, Status};
use nv_shell::tab_decorations::{
    DecorationData, Letter, file_decoration, git_decoration, git_status_for, marker_decoration,
    merge, title_with_decoration,
};
use std::path::{Path, PathBuf};

fn data(
    weight: u32,
    color: Option<&'static str>,
    letter: Option<Letter>,
    tip: Option<&str>,
) -> DecorationData {
    DecorationData {
        weight,
        color,
        letter,
        tooltip: tip.map(str::to_string),
        strikethrough: false,
    }
}

fn text(s: &str) -> Option<Letter> {
    Some(Letter::Text(s.into()))
}

fn git_m() -> DecorationData {
    git_decoration(Status::Modified)
}

fn one_error() -> DecorationData {
    marker_decoration(1, 0).unwrap()
}

#[test]
fn merging_sorts_by_weight_and_the_highest_weight_colour_wins() {
    // The input order is the reverse of the weight order.
    let d = merge(vec![git_m(), one_error()], false).unwrap();
    assert_eq!(d.color, Some("list.errorForeground"));
    let d = merge(vec![one_error(), git_m()], false).unwrap();
    assert_eq!(d.color, Some("list.errorForeground"));
}

#[test]
fn letters_are_joined_in_weight_order_with_a_comma_and_a_space() {
    let d = merge(vec![git_m(), one_error()], false).unwrap();
    assert_eq!(d.badge, Some(Badge::Text("1, M".into())));
    // Equal weights keep the input order, and equal letters are not collapsed.
    let d = merge(
        vec![
            data(10, None, text("B"), None),
            data(10, None, text("A"), None),
            data(10, None, text("A"), None),
        ],
        false,
    )
    .unwrap();
    assert_eq!(d.badge, Some(Badge::Text("B, A, A".into())));
}

#[test]
fn tooltips_are_joined_with_a_bullet_in_weight_order() {
    let d = merge(vec![git_m(), one_error()], false).unwrap();
    assert_eq!(
        d.tooltip.as_deref(),
        Some("1 problem in this file \u{2022} Modified")
    );
    // Blank tooltips drop out and equal ones collapse (`distinct`).
    let d = merge(
        vec![
            data(3, None, None, Some("same")),
            data(2, None, None, Some("  ")),
            data(1, None, None, Some("same")),
            data(0, None, None, Some("other")),
        ],
        false,
    )
    .unwrap();
    assert_eq!(d.tooltip.as_deref(), Some("same \u{2022} other"));
}

#[test]
fn a_missing_colour_falls_back_to_the_next_entry() {
    let d = merge(
        vec![
            data(800, None, text("1"), None),
            data(
                10,
                Some("gitDecoration.modifiedResourceForeground"),
                text("M"),
                None,
            ),
        ],
        false,
    )
    .unwrap();
    assert_eq!(d.color, Some("gitDecoration.modifiedResourceForeground"));
    assert_eq!(
        merge(vec![data(1, None, text("x"), None)], false)
            .unwrap()
            .color,
        None
    );
}

#[test]
fn any_strikethrough_strikes_the_label() {
    let mut deleted = git_decoration(Status::Deleted);
    deleted.weight = 1;
    let d = merge(vec![one_error(), deleted], false).unwrap();
    assert!(d.strikethrough);
    assert!(!merge(vec![one_error()], false).unwrap().strikethrough);
}

#[test]
fn an_icon_letter_beats_text_letters() {
    let d = merge(
        vec![
            data(30, None, Some(Letter::Icon("lock-small")), None),
            data(10, None, text("M"), None),
        ],
        false,
    )
    .unwrap();
    assert_eq!(d.badge, Some(Badge::Icon("lock-small")));
    // Whichever weighs more, the first icon in weight order wins over any text.
    let d = merge(
        vec![
            data(10, None, Some(Letter::Icon("lock-small")), None),
            data(800, None, text("1"), None),
        ],
        false,
    )
    .unwrap();
    assert_eq!(d.badge, Some(Badge::Icon("lock-small")));
}

#[test]
fn the_bubble_form_shows_the_emphasis_glyph_and_the_contains_emphasized_items_tooltip() {
    let d = merge(vec![git_m(), one_error()], true).unwrap();
    // U+EA71, the codicon `circle-filled`; the caller draws it at 0.4 opacity.
    assert_eq!(d.badge, Some(Badge::Icon("circle-filled")));
    assert_eq!(d.tooltip.as_deref(), Some("Contains emphasized items"));
    assert_eq!(d.color, Some("list.errorForeground"));
}

#[test]
fn an_empty_list_has_no_decoration() {
    assert_eq!(merge(Vec::new(), false), None);
    assert_eq!(merge(Vec::new(), true), None);
}

#[test]
fn marker_decorations_count_errors_and_warnings_only_and_cap_the_letter_at_nine_plus() {
    let m = |e, w| marker_decoration(e, w);
    let d = m(1, 0).unwrap();
    assert_eq!(
        (d.weight, d.color, d.letter.clone(), d.tooltip.as_deref()),
        (
            800,
            Some("list.errorForeground"),
            text("1"),
            Some("1 problem in this file")
        )
    );
    let d = m(0, 3).unwrap();
    assert_eq!(
        (d.weight, d.color, d.letter.clone(), d.tooltip.as_deref()),
        (
            400,
            Some("list.warningForeground"),
            text("3"),
            Some("3 problems in this file")
        )
    );
    let d = m(2, 5).unwrap();
    assert_eq!(
        (d.weight, d.color, d.letter.clone(), d.tooltip.as_deref()),
        (
            800,
            Some("list.errorForeground"),
            text("7"),
            Some("7 problems in this file")
        )
    );
    assert_eq!(m(10, 0).unwrap().letter, text("9+"));
    assert_eq!(m(9, 0).unwrap().letter, text("9"));
    assert_eq!(m(0, 0), None);
}

#[test]
fn git_decorations_use_the_status_letter_text_colour_and_strike_through() {
    let d = git_decoration(Status::Deleted);
    assert_eq!(
        (
            d.weight,
            d.color,
            d.letter.clone(),
            d.tooltip.as_deref(),
            d.strikethrough
        ),
        (
            10,
            Some("gitDecoration.deletedResourceForeground"),
            text("D"),
            Some("Deleted"),
            true
        )
    );
    let d = git_decoration(Status::Untracked);
    assert_eq!(d.letter, text("U"));
    assert_eq!(d.color, Some("gitDecoration.untrackedResourceForeground"));
    assert!(!d.strikethrough);
}

fn res(path: &str, status: Status) -> Resource {
    Resource {
        path: PathBuf::from(path),
        original: None,
        status,
    }
}

#[test]
fn git_status_prefers_merge_then_working_tree_then_index() {
    let state = RepoState {
        merge: vec![res("/w/m.txt", Status::BothModified)],
        index: vec![
            res("/w/m.txt", Status::IndexModified),
            res("/w/w.txt", Status::IndexAdded),
            res("/w/i.txt", Status::IndexAdded),
        ],
        working_tree: vec![
            res("/w/m.txt", Status::Modified),
            res("/w/w.txt", Status::Modified),
            res("/w/u.txt", Status::Untracked),
        ],
        ..RepoState::default()
    };
    let at = |p: &str| git_status_for(&state, Path::new(p));
    assert_eq!(at("/w/m.txt"), Some(Status::BothModified));
    assert_eq!(at("/w/w.txt"), Some(Status::Modified));
    assert_eq!(at("/w/u.txt"), Some(Status::Untracked));
    assert_eq!(at("/w/i.txt"), Some(Status::IndexAdded));
    assert_eq!(at("/w/none.txt"), None);
}

#[test]
fn the_file_decoration_weight_sits_between_git_and_markers() {
    let file = file_decoration(true, false).unwrap().weight;
    assert!(
        git_m().weight < file,
        "git {} < file {file}",
        git_m().weight
    );
    assert!(file < marker_decoration(0, 1).unwrap().weight);
    assert_eq!(file_decoration(false, false), None);
    // One provider: a deleted read-only file is one entry with both words.
    let both = file_decoration(true, true).unwrap();
    assert_eq!(both.tooltip.as_deref(), Some("Deleted, Read-only"));
    assert_eq!(both.letter, Some(Letter::Icon("lock-small")));
    assert!(both.strikethrough);
}

#[test]
fn the_title_gets_the_bullet_and_tooltip_only_when_there_is_one() {
    let with = decoration_for(true, false);
    assert_eq!(
        title_with_decoration("/w/a.txt", &with),
        "/w/a.txt \u{2022} Deleted"
    );
    assert_eq!(
        title_with_decoration("/w/a.txt", &TabDecoration::default()),
        "/w/a.txt"
    );
}
