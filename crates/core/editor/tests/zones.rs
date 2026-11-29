//! View zones: blank space below a line that moves the rows below it down.
use nv_editor::testing::{editor, exec, type_into};

#[test]
fn a_zone_pushes_the_rows_below_it_down() {
    let mut ed = editor("|a\nb\nc\nd");
    let id = ed.add_zone(2, 2.5); // below "b" (row 1)
    let zones = ed.zones();
    assert_eq!(zones.len(), 1);
    assert_eq!(
        (zones[0].id, zones[0].after_row, zones[0].top),
        (id, 1, 2.0)
    );
    assert_eq!(ed.layout_row(1), 1.0);
    assert_eq!(ed.layout_row(2), 4.5);
    assert_eq!(ed.layout_row(3), 5.5);
    assert_eq!(ed.layout_rows(), 6.5);
    // The zone belongs to the row above it.
    assert_eq!(ed.row_at_layout(1.5), 1);
    assert_eq!(ed.row_at_layout(4.4), 1);
    assert_eq!(ed.row_at_layout(4.5), 2);
    assert_eq!(ed.row_at_layout(99.0), 3);
    assert_eq!(ed.row_at_layout(-3.0), 0);
}

#[test]
fn zones_after_one_row_stack_in_the_order_they_were_added() {
    let mut ed = editor("|a\nb");
    let first = ed.add_zone(0, 1.0);
    let second = ed.add_zone(1, 2.0);
    let tops: Vec<_> = ed.zones().iter().map(|z| (z.id, z.top)).collect();
    assert_eq!(tops, vec![(first, 1.0), (second, 2.0)]);
    assert_eq!(ed.layout_row(1), 4.0);
}

#[test]
fn the_anchor_follows_edits_and_removal_restores_the_layout() {
    let mut ed = editor("a\n|b\nc");
    let id = ed.add_zone(2, 3.0);
    type_into(&mut ed, "x\n\n");
    // "a\nx\n\nb\nc": the zone is still under "b", now row 3.
    assert_eq!(ed.zones()[0].after_row, 3);
    exec(&mut ed, "undo");
    assert_eq!(ed.zones()[0].after_row, 1);
    assert!(ed.remove_zone(id));
    assert!(!ed.remove_zone(id));
    assert_eq!(ed.layout_row(2), 2.0);
    assert!(!ed.has_zones());
}

#[test]
fn scrolling_and_reveal_count_zone_rows() {
    let text: String = (0..20).map(|i| format!("{i}\n")).collect();
    let mut ed = editor(&format!("|{text}"));
    ed.set_viewport_rows(5);
    ed.add_zone(0, 10.0);
    // The last row (20) is at layout row 30: the scroll range grows by the zone.
    ed.set_scroll_row(100.0);
    assert_eq!(ed.scroll_row(), 30.0);
    ed.set_scroll_row(0.0);
    // Row 3 is at layout row 13; revealing the cursor there brings it to the bottom.
    exec(&mut ed, "cursorDown");
    exec(&mut ed, "cursorDown");
    exec(&mut ed, "cursorDown");
    assert_eq!(ed.scroll_row(), 9.0);
    // A zone taller than the viewport shows its top with the line above it.
    ed.set_scroll_row(20.0);
    ed.reveal_layout_rows(0.0, 11.0);
    assert_eq!(ed.scroll_row(), 0.0);
}

#[test]
fn a_zone_at_the_end_of_the_text_and_on_an_empty_text() {
    let mut ed = editor("|");
    ed.add_zone(99, 2.0);
    assert_eq!(ed.zones()[0].after_row, 0);
    assert_eq!(ed.layout_rows(), 3.0);
    assert_eq!(ed.row_at_layout(2.5), 0);
}

#[test]
fn the_row_at_a_layout_position_builds_no_zone_layout() {
    let text: String = (0..200).map(|i| format!("line {i}\n")).collect();
    let mut ed = editor(&format!("|{text}"));
    ed.add_zone(ed.rope().line_to_byte(100), 3.0);
    ed.add_zone(ed.rope().line_to_byte(100), 2.0);
    ed.add_zone(ed.rope().line_to_byte(150), 4.0);
    let built = ed.zone_layouts_built();
    // Rows 0..=100 are above the zones, 101.. are 5 further down, 151.. 9.
    assert_eq!(ed.row_at_layout(50.5), 50);
    assert_eq!(ed.row_at_layout(100.9), 100);
    assert_eq!(
        ed.row_at_layout(105.9),
        100,
        "inside the zones: the row above"
    );
    assert_eq!(ed.row_at_layout(106.0), 101);
    assert_eq!(ed.row_at_layout(155.9), 150);
    assert_eq!(ed.row_at_layout(159.9), 150, "inside the third zone");
    assert_eq!(ed.row_at_layout(160.0), 151);
    assert_eq!(ed.row_at_layout(9999.0), 200);
    assert_eq!(ed.row_at_layout(-1.0), 0);
    assert_eq!(ed.zone_layouts_built(), built, "no Vec was built");
}

#[test]
fn setting_the_wrap_it_already_has_does_no_layout_work() {
    use nv_display::{WordBreak, WrapIndent, WrapSpec};
    let text: String = (0..50).map(|i| format!("line {i}\n")).collect();
    let mut ed = editor(&format!("|{text}"));
    ed.add_zone(ed.rope().line_to_byte(10), 3.0);
    let spec = WrapSpec {
        column: 40,
        indent: WrapIndent::None,
        word_break: WordBreak::Normal,
        tab_size: 4,
    };
    ed.set_wrap(Some(spec));
    let (built, rewraps) = (ed.zone_layouts_built(), ed.rewraps_run());
    assert!(!ed.set_wrap(Some(spec)));
    assert_eq!(
        ed.rewraps_run(),
        rewraps,
        "not even the top row was looked up"
    );
    assert_eq!(
        ed.zone_layouts_built(),
        built,
        "an unchanged spec re-wraps nothing"
    );
}

#[test]
fn a_zone_above_a_line_sits_below_the_line_before_it_and_above_the_first_row() {
    let mut ed = editor("|a\nb\nc");
    let first = ed.add_zone_above(0, 1.5);
    let third = ed.add_zone_above(4, 2.0); // above "c" (row 2)
    let zones = ed.zones();
    assert_eq!(
        zones
            .iter()
            .map(|z| (z.id, z.top, z.above_first))
            .collect::<Vec<_>>(),
        vec![(first, 0.0, true), (third, 3.5, false)]
    );
    // Rows: a at 1.5, b at 2.5, zone 3.5..5.5, c at 5.5.
    assert_eq!(ed.layout_row(0), 1.5);
    assert_eq!(ed.layout_row(1), 2.5);
    assert_eq!(ed.layout_row(2), 5.5);
    assert_eq!(ed.layout_rows(), 6.5);
    // The zone above the first row belongs to the first row; layout positions map back.
    assert_eq!(ed.row_at_layout(0.5), 0);
    assert_eq!(ed.row_at_layout(1.5), 0);
    assert_eq!(ed.row_at_layout(2.5), 1);
    assert_eq!(ed.row_at_layout(4.0), 1);
    assert_eq!(ed.row_at_layout(5.5), 2);
    assert_eq!(ed.display_scroll(1.0), 0.0);
    assert_eq!(ed.layout_scroll(0.0), 1.5);
    assert!(ed.remove_zone(first));
    assert_eq!(ed.layout_row(0), 0.0);
}

#[test]
fn many_zones_cost_one_index_per_change_not_a_walk_per_lookup() {
    // 2000 lines with a zone above each: the lens case.
    let text: String = (0..2000).map(|i| format!("l{i}\n")).collect();
    let mut ed = editor(&format!("|{text}"));
    for i in 0..2000 {
        let at = ed.rope().line_to_byte(i);
        ed.add_zone_above(at, 1.0);
    }
    assert_eq!(ed.zone_indexes_built(), 0, "adding builds nothing");
    for row in (0..2000).step_by(7) {
        let y = ed.layout_row(row);
        assert_eq!(ed.row_at_layout(y), row);
    }
    assert_eq!(ed.layout_rows(), 4001.0);
    assert_eq!(ed.zone_indexes_built(), 1);
    assert_eq!(ed.zones().len(), 2000);
    assert_eq!(ed.zone_indexes_built(), 1);
    // A zone change, an edit, a fold each rebuild it once.
    let id = ed.zones()[5].id;
    ed.set_zone_rows(id, 3.0);
    assert_eq!(ed.layout_rows(), 4003.0);
    assert_eq!(ed.zone_indexes_built(), 2);
    type_into(&mut ed, "x");
    let _ = ed.layout_row(100);
    assert_eq!(ed.zone_indexes_built(), 3);
    let _ = ed.layout_row(101);
    assert_eq!(ed.zone_indexes_built(), 3);
}

#[test]
fn a_range_of_zones_costs_the_zones_it_shows() {
    let text: String = (0..2000).map(|i| format!("l{i}\n")).collect();
    let mut ed = editor(&format!("|{text}"));
    for i in 0..2000 {
        let at = ed.rope().line_to_byte(i);
        ed.add_zone_above(at, 1.0);
    }
    let all = ed.zones();
    let made = ed.zones_laid_out();
    // A 40-row screen from layout row 1000: the same zones as the whole list gives there.
    let shown = ed.zones_between(1000.0, 1040.0);
    assert_eq!(ed.zones_laid_out() - made, shown.len() as u64);
    assert!(shown.len() <= 21, "{} zones for 40 rows", shown.len());
    let want: Vec<_> = all
        .iter()
        .filter(|z| z.top < 1040.0 && z.top + z.rows > 1000.0)
        .copied()
        .collect();
    assert_eq!(shown, want);
    // Past the end and before the start.
    assert!(ed.zones_between(9000.0, 9040.0).is_empty());
    assert_eq!(ed.zones_between(0.0, 3.0), all[..2].to_vec());
    // A zone that starts above the range but reaches into it is shown.
    let z = all[600];
    let inside = ed.zones_between(z.top + 0.5, z.top + 0.6);
    assert_eq!(inside.first().map(|z| z.id), Some(z.id));
}

#[test]
fn a_zone_above_a_line_stays_with_it_when_a_line_break_is_typed_before_it() {
    // The cursor is at the end of "a", the line above "b" (which has the zone above it).
    let mut ed = editor("a|\nb\nc");
    let b = ed.rope().line_to_byte(1);
    ed.add_zone_above(b, 1.0);
    assert_eq!(ed.zones()[0].after_row, 0);
    type_into(&mut ed, "\n");
    // "a", "", "b", "c": the zone follows the empty line, still above "b".
    let z = ed.zones()[0];
    assert_eq!((z.after_row, z.above_first), (1, false));
    assert_eq!(ed.layout_row(2), 3.0, "b is pushed down by the zone");
    // Text typed at the start of its own line leaves the zone above that line.
    let mut ed = editor("a\n|b\nc");
    let b = ed.rope().line_to_byte(1);
    ed.add_zone_above(b, 1.0);
    type_into(&mut ed, "x");
    assert_eq!(ed.zones()[0].after_row, 0);
    // The first line: a line typed at its start keeps the zone above the text, not above the
    // new line (the zone stays on top).
    let mut ed = editor("|a\nb");
    ed.add_zone_above(0, 1.0);
    assert!(ed.zones()[0].above_first);
    type_into(&mut ed, "\n");
    assert_eq!(
        ed.zones()[0].after_row,
        0,
        "the zone follows `a` below the new line"
    );
    assert!(!ed.zones()[0].above_first);
}

#[test]
fn injected_text_does_not_rebuild_the_zone_index() {
    // Rows never depend on injections (wrapping ignores them, B-4): a hint reply or the
    // blame annotation moving with the cursor keeps the index of 400 lens zones.
    use nv_display::{InjectSide, InjectStyle, Injection};
    let text: String = (0..400).map(|i| format!("l{i}\n")).collect();
    let mut ed = editor(&format!("|{text}"));
    for i in 0..400 {
        let at = ed.rope().line_to_byte(i);
        ed.add_zone_above(at, 1.0);
    }
    let _ = ed.layout_row(10);
    assert_eq!(ed.zone_indexes_built(), 1);
    let at = ed.rope().line_to_byte(3) + 1;
    ed.set_injections(
        nv_editor::InjectOwner::INLAY_HINTS,
        vec![Injection {
            offset: at,
            text: ": i32".into(),
            side: InjectSide::After,
            style: InjectStyle::Plain,
            id: 1,
        }],
    );
    let _ = ed.layout_row(10);
    assert_eq!(ed.zone_indexes_built(), 1, "an injection keeps the index");
    // A lens reply sets every kept zone to the height it has.
    let ids: Vec<_> = ed.zones().iter().map(|z| z.id).collect();
    for id in ids {
        ed.set_zone_rows_unsettled(id, 1.0);
    }
    ed.settle_zones();
    let _ = ed.layout_row(10);
    assert_eq!(
        ed.zone_indexes_built(),
        1,
        "the same heights keep the index"
    );
}

#[test]
fn a_zone_widget_on_a_line_comes_before_the_lens_of_the_next_line() {
    // `LinesLayout` orders the zones after one line by `ordinal ?? afterColumn`: a widget's
    // column, then a lens zone's 1073741824. The lens was there first (older id) and still
    // stays glued to its line, below the widget.
    let mut ed = editor("|fn a() {}\n    x\nfn b() {}\n");
    let lens = ed.add_zone_above(ed.rope().line_to_byte(2), 1.0);
    let widget = ed.add_zone(ed.rope().line_to_byte(1) + 4, 5.0);
    let zones: Vec<_> = ed
        .zones()
        .iter()
        .map(|z| (z.id, z.after_row, z.top))
        .collect();
    assert_eq!(zones, vec![(widget, 1, 2.0), (lens, 1, 7.0)]);
    // Two widgets after one line: by column, whatever the order they were added in.
    let left = ed.add_zone(ed.rope().line_to_byte(1), 1.0);
    let order: Vec<_> = ed.zones().iter().map(|z| z.id).collect();
    assert_eq!(order, vec![left, widget, lens]);
}
