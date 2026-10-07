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
