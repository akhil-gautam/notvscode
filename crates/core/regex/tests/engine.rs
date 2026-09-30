//! The engine choice: `regex` first, `fancy-regex` only for syntax `regex` lacks.
use nv_regex::{Budget, SearchRegex};
use std::time::{Duration, Instant};

#[test]
fn plain_patterns_stay_on_the_linear_engine() {
    assert!(!SearchRegex::new("a+b", false).unwrap().is_fancy());
    assert!(SearchRegex::new("a(?=b)", false).unwrap().is_fancy());
    assert!(SearchRegex::new("(a)\\1", false).unwrap().is_fancy());
    // Too big for `regex` is not handed to the backtracker.
    assert!(SearchRegex::new("a{1000}{1000}", false).is_err());
    // Broken for both: `regex`'s message.
    let err = SearchRegex::new("(?<=a", false).unwrap_err();
    assert!(!err.is_empty());
}

#[test]
fn both_engines_share_flags_and_group_access() {
    for source in ["^B(\\w)$", "^B(\\w)$(?!x)"] {
        let re = SearchRegex::new(source, true).unwrap();
        let hay = "bc\r\nBd\nbe";
        let mut budget = Budget::new(Duration::from_secs(60));
        let found: Vec<_> = re.find_iter(hay, &mut budget).collect();
        assert_eq!(found, [0..2, 4..6, 7..9], "{source}");
        let caps: Vec<_> = re
            .captures_iter(hay, &mut budget)
            .map(|c| c.strings())
            .collect();
        assert_eq!(caps[1], [Some("Bd".to_string()), Some("d".to_string())]);
        assert_eq!(re.find_at("xx\nbq", 1, &mut budget), Some(3..5));
        assert!(!budget.is_exhausted());
    }
}

/// `(a|a)*\1b` stays in the backtracking VM (fancy-regex cannot delegate it), so a run of
/// `a`s hits the backtrack limit. The search stops and reports it; a search over many
/// lines shares one budget, so the first line that gives up ends the whole search instead
/// of each line spending its own (the probe froze for 19 s over 200 lines).
#[test]
fn a_backtracking_blowup_exhausts_the_search_budget() {
    let re = SearchRegex::new("(a|a)*\\1b", false).unwrap();
    assert!(re.is_fancy());
    let line = "a".repeat(40);
    let mut budget = Budget::new(Duration::from_secs(60));
    assert_eq!(re.find_iter(&line, &mut budget).count(), 0);
    assert!(budget.is_exhausted(), "the backtrack limit was hit");
    let t = Instant::now();
    let mut budget = Budget::new(Duration::from_secs(60));
    let mut searched = 0;
    for _ in 0..200 {
        searched += 1;
        let caps = re.captures_iter(&line, &mut budget).count();
        assert_eq!(caps, 0);
        if budget.is_exhausted() {
            break;
        }
    }
    assert_eq!(searched, 1);
    // Once used up, the budget ends every later search of the same run at once.
    assert_eq!(re.find_iter(&line, &mut budget).count(), 0);
    assert!(t.elapsed() < Duration::from_secs(20), "{:?}", t.elapsed());
    // A pattern that backtracks without hitting the limit runs out of time instead.
    let slow = SearchRegex::new("(a|b)*\\1c", false).unwrap();
    let mut budget = Budget::new(Duration::ZERO);
    assert_eq!(slow.find_iter("abab", &mut budget).count(), 0);
    assert!(budget.is_exhausted());
    // The linear engine never uses the budget up.
    let plain = SearchRegex::new("a+", false).unwrap();
    let mut budget = Budget::new(Duration::ZERO);
    assert_eq!(plain.find_iter("aa b aaa", &mut budget).count(), 2);
    assert!(!budget.is_exhausted());
}

/// A look-ahead the backtracker delegates (`(?=.*foo)`) scans to the line's end on every
/// attempt: quadratic in the line, and one attempt cannot be interrupted, so the budget's
/// deadline never fires (10 s on a 200k-char line). Lines over [`MAX_BACKTRACKING_LINE`]
/// chars are skipped and counted instead; the linear engine searches them as usual.
#[test]
fn the_backtracker_skips_long_lines_and_counts_them() {
    use nv_regex::MAX_BACKTRACKING_LINE;
    let long = "a".repeat(200_000);
    let re = SearchRegex::new("(?=.*foo)bar", false).unwrap();
    let mut budget = Budget::new(Duration::from_millis(500));
    let t = Instant::now();
    assert_eq!(re.find_iter(&long, &mut budget).count(), 0);
    assert!(
        t.elapsed() < Duration::from_millis(100),
        "{:?}",
        t.elapsed()
    );
    assert_eq!(budget.long_lines_skipped(), 1);
    assert!(!budget.is_exhausted(), "not an error: the rest is searched");
    // Short lines still match.
    assert_eq!(re.captures_iter("bar foo", &mut budget).count(), 1);
    assert_eq!(re.captures_iter(&long, &mut budget).count(), 0);
    assert_eq!(re.find_at(&long, 0, &mut budget), None);
    assert_eq!(budget.long_lines_skipped(), 3);
    // A line just under the limit is searched (a cheap look-ahead: one step a position);
    // multi-byte text is measured in chars.
    let cheap = SearchRegex::new("x(?=y)", false).unwrap();
    let under = format!("{}xy", "a".repeat(MAX_BACKTRACKING_LINE - 3));
    assert_eq!(under.chars().count(), MAX_BACKTRACKING_LINE - 1);
    assert_eq!(cheap.find_iter(&under, &mut budget).count(), 1);
    let wide = "é".repeat(MAX_BACKTRACKING_LINE - 10) + "xy";
    assert_eq!(cheap.find_iter(&wide, &mut budget).count(), 1);
    let over = format!("{}xy", "a".repeat(MAX_BACKTRACKING_LINE));
    assert_eq!(cheap.find_iter(&over, &mut budget).count(), 0);
    assert_eq!(budget.long_lines_skipped(), 4);
    // The linear engine is not limited.
    let plain = SearchRegex::new("a+", false).unwrap();
    assert_eq!(plain.find_iter(&long, &mut budget).count(), 1);
    assert_eq!(budget.long_lines_skipped(), 4);
    assert_eq!(nv_regex::long_lines_message(1), "1 long line was skipped");
    assert_eq!(nv_regex::long_lines_message(3), "3 long lines were skipped");
}

/// A multi-line search hands the backtracker the whole text as one uninterruptible call,
/// costing up to the square of its length even when every line is short. Past
/// `MAX_BACKTRACKING_TEXT` chars it is not searched, and the search says it gave up.
#[test]
fn the_backtracker_gives_up_on_a_long_text_of_short_lines() {
    use nv_regex::{MAX_BACKTRACKING_LINE, MAX_BACKTRACKING_TEXT};
    // 50 lines just under the line limit: 1.28 s in one call before the fix.
    let line = "bar ".repeat((MAX_BACKTRACKING_LINE - 1_000) / 4);
    let text = vec![line; 50].join("\n");
    for pattern in ["(?=.*foo)bar\\n", "(?=[\\s\\S]*foo)bar"] {
        let re = SearchRegex::new(pattern, false).unwrap();
        let mut budget = Budget::new(Duration::from_millis(500));
        let t = Instant::now();
        assert_eq!(re.find_iter(&text, &mut budget).count(), 0, "{pattern}");
        assert!(budget.is_exhausted(), "{pattern}: reported");
        let mut budget = Budget::new(Duration::from_millis(500));
        assert_eq!(re.captures_iter(&text, &mut budget).count(), 0, "{pattern}");
        assert!(budget.is_exhausted(), "{pattern}: reported");
        // Seconds before the fix; the scan for the cap is linear.
        assert!(
            t.elapsed() < Duration::from_secs(1),
            "{pattern}: {:?}",
            t.elapsed()
        );
        assert_eq!(budget.long_lines_skipped(), 0);
    }
    // Just under the cap is searched (a cheap look-ahead); multi-byte text counts chars.
    let cheap = SearchRegex::new("x(?=y\\n)", false).unwrap();
    let lines = |c: &str, chars: usize| {
        let line = c.repeat(999);
        let mut text = String::new();
        while text.chars().count() + 1_000 < chars {
            text.push_str(&line);
            text.push('\n');
        }
        text + "xy\n"
    };
    for c in ["a", "é"] {
        let under = lines(c, MAX_BACKTRACKING_TEXT);
        assert!(under.chars().count() <= MAX_BACKTRACKING_TEXT);
        let mut budget = Budget::new(Duration::from_secs(5));
        assert_eq!(cheap.find_iter(&under, &mut budget).count(), 1, "{c}");
        assert!(!budget.is_exhausted());
        let over = lines(c, MAX_BACKTRACKING_TEXT + 2_000);
        assert_eq!(cheap.find_iter(&over, &mut budget).count(), 0, "{c}");
        assert!(budget.is_exhausted());
    }
    // The linear engine is not limited.
    let plain = SearchRegex::new("bar \\n", false).unwrap();
    let mut budget = Budget::new(Duration::from_millis(500));
    assert_eq!(plain.find_iter(&text, &mut budget).count(), 49);
}
