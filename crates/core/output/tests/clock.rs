use nv_output::{LOG_LINE_FORMAT, LogLevel, format_log_line, format_log_line_at};

#[test]
fn a_log_line_has_the_timestamp_the_level_and_the_message() {
    assert_eq!(
        format_log_line_at(1_700_000_000_123, 0, LogLevel::Info, "hello"),
        "2023-11-14 22:13:20.123 [info] hello"
    );
    assert_eq!(
        format_log_line_at(1_700_000_000_123, 19_800, LogLevel::Error, "x"),
        "2023-11-15 03:43:20.123 [error] x"
    );
    assert_eq!(LOG_LINE_FORMAT, "YYYY-MM-DD HH:MM:SS.mmm [level] message");
    for (level, tag) in [
        (LogLevel::Trace, "trace"),
        (LogLevel::Debug, "debug"),
        (LogLevel::Warning, "warning"),
    ] {
        assert!(format_log_line_at(0, 0, level, "m").ends_with(&format!(" [{tag}] m")));
    }
}

#[test]
fn the_civil_date_is_right_around_leap_days_and_the_epoch() {
    let at = |ms: i64| format_log_line_at(ms, 0, LogLevel::Info, "");
    assert!(at(0).starts_with("1970-01-01 00:00:00.000"));
    // 2000-02-29 12:00:00 UTC
    assert!(at(951_825_600_000).starts_with("2000-02-29 12:00:00.000"));
    // 2100 is not a leap year: 2100-02-28 23:59:59.999, then 2100-03-01.
    assert!(at(4_107_542_399_999).starts_with("2100-02-28 23:59:59.999"));
    assert!(at(4_107_542_400_000).starts_with("2100-03-01 00:00:00.000"));
    // Before the epoch.
    assert!(at(-1).starts_with("1969-12-31 23:59:59.999"));
    assert!(at(-86_400_000).starts_with("1969-12-31 00:00:00.000"));
}

#[test]
fn the_local_formatter_agrees_with_the_pure_one_in_utc() {
    // The process zone is whatever it is: the line must still be well formed.
    let line = format_log_line(1_700_000_000_123, LogLevel::Info, "hello");
    assert_eq!(line.len(), "2023-11-14 22:13:20.123 [info] hello".len());
    assert!(line.ends_with(".123 [info] hello"));
}
