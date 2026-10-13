//! Find in the terminal buffer.
use alacritty_terminal::grid::Dimensions;
use nv_terminal::search::{GridPoint, MAX_MATCHES, Match, SearchQuery, pattern};
use nv_terminal::{Terminal, TerminalOptions, TerminalSize};
use std::time::{Duration, Instant};

fn term(cols: u16, rows: u16, scrollback: usize) -> Terminal {
    let size = TerminalSize {
        cols,
        rows,
        cell_width: 7.0,
        cell_height: 14.0,
    };
    Terminal::new_test(
        size,
        TerminalOptions {
            scrollback,
            ..TerminalOptions::default()
        },
    )
}

fn q(text: &str) -> SearchQuery {
    SearchQuery {
        text: text.into(),
        ..SearchQuery::default()
    }
}

fn at(line: i32, column: usize) -> GridPoint {
    GridPoint { line, column }
}

fn history(t: &Terminal) -> i32 {
    t.with_term(|term| term.history_size() as i32)
}

#[test]
fn finds_text_on_the_screen_and_in_the_scrollback() {
    let mut t = term(20, 10, 1000);
    for i in 0..200 {
        t.feed(format!("line {i}\r\n").as_bytes());
    }
    let found = t.find_all(&q("line 7"));
    // line 7, 70..=79 and 700.. does not exist: 11 lines.
    assert_eq!(found.len(), 11);
    assert!(
        found[0].start.line < history(&t),
        "line 7 is far up in the scrollback"
    );
    assert_eq!(found[0].start.column, 0);
    assert_eq!(found[0].end.column, 5);
    assert!(
        found.windows(2).all(|w| w[0].start < w[1].start),
        "in order"
    );
    // The screen shows lines 191..=199 and the cursor's line; "line 195" is on it.
    let on_screen = t.find_all(&q("line 195"));
    assert_eq!(on_screen.len(), 1);
    assert!(on_screen[0].start.line >= history(&t));
}

#[test]
fn case_sensitivity_whole_word_and_regex_options() {
    let mut t = term(40, 5, 100);
    t.feed(b"foo Foo FOO foobar a_foo foo.\r\n");
    let count = |query: SearchQuery| t.find_all(&query).len();
    assert_eq!(
        count(q("Foo")),
        6,
        "insensitive: foo Foo FOO foo(bar) a_foo foo"
    );
    let sensitive = SearchQuery {
        case_sensitive: true,
        ..q("Foo")
    };
    assert_eq!(
        count(sensitive),
        1,
        "only Foo, though the text has an uppercase letter"
    );
    let sensitive_lower = SearchQuery {
        case_sensitive: true,
        ..q("foo")
    };
    assert_eq!(count(sensitive_lower), 4, "foo, foo(bar), a_foo, foo.");
    let word = SearchQuery {
        whole_word: true,
        ..q("foo")
    };
    // foo, Foo, FOO and `foo.`: not foobar, not a_foo (`_` is a word character).
    assert_eq!(count(word), 4);
    let regex = SearchQuery {
        regex: true,
        ..q("fo+")
    };
    assert_eq!(count(regex), 6);
    let regex_case = SearchQuery {
        regex: true,
        case_sensitive: true,
        ..q("F[a-z]+")
    };
    assert_eq!(count(regex_case), 1);
    // Plain text is not a regular expression.
    assert_eq!(count(q("foo.")), 1);
    assert_eq!(count(q("fo+")), 0);
}

#[test]
fn bad_queries_find_nothing() {
    let mut t = term(40, 5, 100);
    t.feed(b"some text (here)\r\n");
    let bad = SearchQuery {
        regex: true,
        ..q("(")
    };
    assert!(t.find_all(&bad).is_empty(), "an invalid regex");
    assert!(t.find_next(&bad, None).is_none());
    assert!(t.find_previous(&bad, None).is_none());
    assert!(t.find_all(&q("")).is_empty());
    assert!(pattern(&q("")).is_none());
    assert!(pattern(&bad).is_none());
    assert_eq!(t.find_all(&q("(here)")).len(), 1, "plain text escapes");
    assert!(
        t.find_all(&q(&"x".repeat(100_000))).is_empty(),
        "a huge query is refused, not compiled"
    );
    // A corpus of odd patterns neither panics nor hangs.
    for text in [
        "*",
        "[",
        "\\",
        "(?i)",
        "a{99999}",
        "(a*)*b",
        "\0",
        "é💥",
        ".*",
        "^",
        "$",
        "\\b",
        "x{1,1000}",
    ] {
        for (regex, whole_word) in [(true, false), (true, true), (false, true), (false, false)] {
            let query = SearchQuery {
                text: text.into(),
                regex,
                whole_word,
                case_sensitive: false,
            };
            let start = Instant::now();
            let _ = t.find_all(&query);
            let _ = t.find_next(&query, None);
            let _ = t.find_previous(&query, None);
            assert!(
                start.elapsed() < Duration::from_secs(2),
                "{text:?} took too long"
            );
        }
    }
}

#[test]
fn a_match_across_a_wrapped_line_is_one_match() {
    let mut t = term(10, 5, 100);
    // One logical line of 25 characters wraps over three rows.
    t.feed(b"aaaaaaaaaaaabcdefgh12345\r\n");
    let found = t.find_all(&q("abcdefgh"));
    assert_eq!(found.len(), 1);
    // Twelve `a`s fill the first row and two cells of the second, `b` is the third cell of
    // it: the match starts on the second `a`.
    assert_eq!(found[0].start, at(1, 1));
    assert_eq!(found[0].end, at(1, 8));
    let across = t.find_all(&q("aab"));
    assert_eq!(across.len(), 1);
    assert_eq!((across[0].start.line, across[0].end.line), (1, 1));
    let wrapped = t.find_all(&q("aaabcd"));
    assert_eq!(wrapped.len(), 1, "{wrapped:?}");
    let two_rows = t.find_all(&q("aaaaaaaaaaaab"));
    assert_eq!(two_rows.len(), 1);
    assert_eq!((two_rows[0].start.line, two_rows[0].end.line), (0, 1));
}

#[test]
fn wide_characters_have_cell_ranges_that_cover_both_cells() {
    let mut t = term(20, 3, 10);
    t.feed("ab日本cd\r\n".as_bytes());
    let found = t.find_all(&q("日本"));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].start, at(0, 2));
    assert_eq!(found[0].end, at(0, 5), "four cells: both wide characters");
    let after = t.find_all(&q("cd"));
    assert_eq!(after[0].start, at(0, 6));
}

#[test]
fn next_and_previous_wrap_around_and_start_from_the_top_or_the_bottom() {
    let mut t = term(20, 4, 100);
    for i in 0..30 {
        t.feed(format!("x{i} hit\r\n").as_bytes());
    }
    let all = t.find_all(&q("hit"));
    assert_eq!(all.len(), 30);
    // No current match: the first from the top, the last from the bottom.
    assert_eq!(t.find_next(&q("hit"), None), Some(all[0]));
    assert_eq!(t.find_previous(&q("hit"), None), Some(all[29]));
    // From a match: the one after it, the one before it.
    assert_eq!(t.find_next(&q("hit"), Some(all[3])), Some(all[4]));
    assert_eq!(t.find_previous(&q("hit"), Some(all[3])), Some(all[2]));
    // Wrapping.
    assert_eq!(t.find_next(&q("hit"), Some(all[29])), Some(all[0]));
    assert_eq!(t.find_previous(&q("hit"), Some(all[0])), Some(all[29]));
    // One match only: it is its own next and previous.
    let one = t.find_all(&q("x17 hit"));
    assert_eq!(one.len(), 1);
    assert_eq!(t.find_next(&q("x17 hit"), Some(one[0])), Some(one[0]));
    assert_eq!(t.find_previous(&q("x17 hit"), Some(one[0])), Some(one[0]));
    assert_eq!(t.find_next(&q("absent"), Some(all[0])), None);
}

#[test]
fn scroll_to_brings_a_match_into_view_and_leaves_a_visible_one() {
    let mut t = term(20, 6, 200);
    for i in 0..100 {
        t.feed(format!("row {i}\r\n").as_bytes());
    }
    let first = t.find_all(&q("row 3"))[0];
    let offset = |t: &Terminal| t.with_term(|term| term.grid().display_offset());
    assert_eq!(offset(&t), 0);
    t.scroll_to(first);
    let o = offset(&t) as i32;
    // The match's line is inside the window of lines the viewport shows.
    let line = first.start.line - history(&t);
    assert!(line >= -o && line <= 5 - o, "{o} {first:?}");
    // A match already on screen does not move it.
    let visible = t.find_all(&q("row 98"))[0];
    t.scroll_to(visible);
    assert_eq!(offset(&t), 0);
    // And back to the bottom for a match there.
    t.scroll_to(first);
    t.scroll_to(visible);
    assert_eq!(offset(&t), 0);
}

#[test]
fn more_than_the_cap_stops_at_the_cap() {
    let mut t = term(20, 5, 60_000);
    for _ in 0..(MAX_MATCHES + 5000) {
        t.feed(b"m\r\n");
    }
    let found = t.find_all(&q("m"));
    assert_eq!(found.len(), MAX_MATCHES);
    assert_eq!(MAX_MATCHES, 20_000, "the bundle's highlight limit");
}

#[test]
fn search_does_not_block_on_a_large_buffer() {
    let mut t = term(80, 24, 100_000);
    let line = format!("{}\r\n", "lorem ipsum dolor sit amet ".repeat(3));
    for _ in 0..100_000 {
        t.feed(line.as_bytes());
    }
    let start = Instant::now();
    let found = t.find_all(&q("dolor"));
    assert_eq!(found.len(), MAX_MATCHES, "capped");
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "{:?}",
        start.elapsed()
    );
    let start = Instant::now();
    assert!(t.find_all(&q("absent from every line")).is_empty());
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "a miss over 100000 lines took {:?}",
        start.elapsed()
    );
    let m: Option<Match> = t.find_previous(&q("lorem"), None);
    assert!(m.is_some());
}

/// The text of buffer row `row` (0 = the oldest kept line).
fn row_text(t: &Terminal, row: i32) -> String {
    use alacritty_terminal::index::{Column, Line, Point};
    t.with_term(|term| {
        let line = Line(row - term.history_size() as i32);
        (0..term.columns())
            .map(|c| term.grid()[Point::new(line, Column(c))].c)
            .collect::<String>()
            .trim_end()
            .to_string()
    })
}

#[test]
fn a_match_keeps_its_row_while_output_scrolls_the_screen() {
    let mut t = term(20, 4, 1000);
    for i in 0..10 {
        t.feed(format!("hit {i}\r\n").as_bytes());
    }
    let before = t.find_all(&q("hit"));
    assert_eq!(before.len(), 10);
    let third = before[2];
    assert_eq!(row_text(&t, third.start.line), "hit 2");
    // Output that matches nothing pushes the screen up into the scrollback.
    for i in 0..5 {
        t.feed(format!("filler {i}\r\n").as_bytes());
    }
    assert_eq!(
        row_text(&t, third.start.line),
        "hit 2",
        "the stored match still sits on its text"
    );
    let after = t.find_all(&q("hit"));
    assert_eq!(after, before, "a new search finds the same rows");
    // Stepping from the match continues from it, not from the top.
    assert_eq!(t.find_next(&q("hit"), Some(third)), Some(before[3]));
    assert_eq!(t.find_previous(&q("hit"), Some(third)), Some(before[1]));
}

#[test]
fn scroll_to_follows_a_match_after_output() {
    let mut t = term(20, 4, 1000);
    for i in 0..30 {
        t.feed(format!("row {i}\r\n").as_bytes());
    }
    let first = t.find_all(&q("row 3"))[0];
    for i in 0..10 {
        t.feed(format!("more {i}\r\n").as_bytes());
    }
    t.scroll_to(first);
    let (offset, history) = t.with_term(|term| {
        (
            term.grid().display_offset() as i32,
            term.history_size() as i32,
        )
    });
    let line = first.start.line - history;
    assert!(line >= -offset && line <= 3 - offset, "{offset} {first:?}");
}

#[test]
fn a_current_match_is_found_again_after_output_pushes_rows_out_of_a_full_scrollback() {
    use nv_terminal::search::reanchor;
    let mut t = term(20, 5, 20);
    // Matches at irregular lines; the scrollback (20 lines) is full long before the end.
    let hits = [3, 4, 9, 10, 11, 17, 24, 25, 31, 36, 37, 40];
    let feed = |t: &mut Terminal, from: usize, to: usize| {
        for i in from..to {
            let line = if hits.contains(&i) {
                format!("hit {i}")
            } else {
                format!("....{i}")
            };
            t.feed(format!("{line}\r\n").as_bytes());
        }
    };
    feed(&mut t, 0, 38);
    assert_eq!(history(&t), 20, "the scrollback is full");
    let old = t.find_all(&q("hit"));
    let current = old[old.len() / 2];
    let print_of_first = t.buffer_row_text(old[0].start.line).unwrap();
    let print_of_current = t.buffer_row_text(current.start.line).unwrap();
    // Three more lines: every stored row is three too low.
    feed(&mut t, 38, 41);
    let new = t.find_all(&q("hit"));
    assert!(
        !new.iter().any(|m| m.start == current.start)
            || new.iter().any(|m| m.start.line == current.start.line),
        "rows moved"
    );
    let print = print_of_current;
    let max = |t: &Terminal| t.buffer_rows() as i32;
    let found = reanchor(
        |l| t.buffer_row_text(l),
        &print,
        &old,
        current,
        &new,
        max(&t),
    )
    .expect("the match is still in the buffer");
    assert_eq!(found.start.line, current.start.line - 3);
    // Nothing moved: it stays where it is.
    let print = t.buffer_row_text(found.start.line).unwrap();
    assert_eq!(
        reanchor(|l| t.buffer_row_text(l), &print, &new, found, &new, max(&t)),
        Some(found)
    );
    // A match that fell out of the buffer is not invented.
    let first = old[0];
    let print = print_of_first;
    feed(&mut t, 41, 70);
    let later = t.find_all(&q("hit"));
    assert_eq!(
        reanchor(
            |l| t.buffer_row_text(l),
            &print,
            &old,
            first,
            &later,
            max(&t)
        ),
        None
    );
}

/// Every line is `hit {i}`: the same column and length on every row, so only the text tells
/// the rows apart.
#[test]
fn periodic_matches_keep_the_current_match_on_its_text() {
    use nv_terminal::search::reanchor;
    let mut t = term(20, 5, 20);
    for i in 0..60 {
        t.feed(format!("hit {i}\r\n").as_bytes());
    }
    assert_eq!(history(&t), 20, "the scrollback is full");
    let old = t.find_all(&q("hit"));
    let current = old[old.len() / 2];
    let text = t.buffer_row_text(current.start.line).unwrap();
    for i in 60..64 {
        t.feed(format!("hit {i}\r\n").as_bytes());
    }
    let new = t.find_all(&q("hit"));
    let found = reanchor(
        |l| t.buffer_row_text(l),
        &text,
        &old,
        current,
        &new,
        t.buffer_rows() as i32,
    )
    .expect("the text is still in the buffer");
    assert_eq!(found.start.line, current.start.line - 4);
    assert_eq!(
        t.buffer_row_text(found.start.line).unwrap(),
        text,
        "on the same text"
    );
}

/// The row the match was on is gone: nothing else is taken for it.
#[test]
fn an_evicted_current_match_is_none() {
    use nv_terminal::search::reanchor;
    let mut t = term(20, 5, 20);
    for i in 0..40 {
        t.feed(format!("hit {i}\r\n").as_bytes());
    }
    let old = t.find_all(&q("hit"));
    let current = old[0];
    let text = t.buffer_row_text(current.start.line).unwrap();
    for i in 40..80 {
        t.feed(format!("hit {i}\r\n").as_bytes());
    }
    let new = t.find_all(&q("hit"));
    assert_eq!(
        reanchor(
            |l| t.buffer_row_text(l),
            &text,
            &old,
            current,
            &new,
            t.buffer_rows() as i32
        ),
        None
    );
}

/// Walking nearest first stops at the shift bound, whatever the number of matches.
#[test]
fn the_walk_is_bounded_by_the_shift() {
    use nv_terminal::search::reanchor;
    let mut t = term(20, 5, 20);
    for i in 0..60 {
        t.feed(format!("hit {i}\r\n").as_bytes());
    }
    let old = t.find_all(&q("hit"));
    let current = *old.last().unwrap();
    let text = t.buffer_row_text(current.start.line).unwrap();
    let new = t.find_all(&q("hit"));
    let reads = std::cell::Cell::new(0);
    let found = reanchor(
        |l| {
            reads.set(reads.get() + 1);
            t.buffer_row_text(l)
        },
        &text,
        &old,
        current,
        &new,
        3,
    );
    assert_eq!(found, Some(current), "unmoved: the first row read is it");
    assert_eq!(reads.get(), 1);
    // Changed text with a bound of 3: at most four rows are read.
    reads.set(0);
    assert_eq!(
        reanchor(
            |l| {
                reads.set(reads.get() + 1);
                t.buffer_row_text(l)
            },
            "other text",
            &old,
            current,
            &new,
            3
        ),
        None
    );
    assert!(reads.get() <= 4, "{} rows read", reads.get());
}

#[test]
fn find_all_with_reads_the_matches_and_the_rows_in_one_go() {
    let mut t = term(20, 10, 1000);
    for i in 0..50 {
        t.feed(format!("line {i}\r\n").as_bytes());
    }
    let (found, seen) = t.find_all_with(&q("line 7"), |list, rows, length| {
        (list.len(), rows(list[0].start.line), rows(-1), length)
    });
    assert_eq!(found, t.find_all(&q("line 7")));
    assert_eq!(seen.0, found.len());
    assert_eq!(seen.1.as_deref(), Some("line 7"));
    assert_eq!(seen.2, None, "past the buffer");
    assert_eq!(seen.3, t.buffer_rows());
    // An invalid query finds nothing and `with` still runs.
    let bad = SearchQuery {
        text: "(".into(),
        regex: true,
        ..SearchQuery::default()
    };
    let (none, ran) = t.find_all_with(&bad, |list, _, _| list.is_empty());
    assert!(none.is_empty() && ran);
}
