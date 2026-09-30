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
