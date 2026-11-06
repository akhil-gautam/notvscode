//! The log channel's line: `YYYY-MM-DD HH:MM:SS.mmm [level] message`, in local time.
use crate::LogLevel;
use std::fmt::Write;

/// The shape of a log line, pinned here in one place. VS Code formats it in the log channel's
/// model (main process), not in wb.js; compare with a real "Git" channel before shipping and
/// change this constant and [`format_log_line_at`] only.
pub const LOG_LINE_FORMAT: &str = "YYYY-MM-DD HH:MM:SS.mmm [level] message";

/// [`format_log_line_at`] in the machine's local time (`localtime_r`; a failure falls back
/// to UTC).
pub fn format_log_line(now_unix_ms: i64, level: LogLevel, message: &str) -> String {
    format_log_line_at(now_unix_ms, local_offset_secs(now_unix_ms), level, message)
}

fn local_offset_secs(now_unix_ms: i64) -> i64 {
    let secs: libc::time_t = now_unix_ms.div_euclid(1000);
    // SAFETY: `tm` is plain data that `localtime_r` fills in; both pointers are valid for
    // the call and `localtime_r` keeps no reference to them.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&secs, &mut tm).is_null() {
            0
        } else {
            tm.tm_gmtoff
        }
    }
}

/// The pure part: the time `utc_offset_secs` east of UTC.
pub fn format_log_line_at(
    now_unix_ms: i64,
    utc_offset_secs: i64,
    level: LogLevel,
    message: &str,
) -> String {
    let local_ms = now_unix_ms.saturating_add(utc_offset_secs.saturating_mul(1000));
    let secs = local_ms.div_euclid(1000);
    let ms = local_ms.rem_euclid(1000);
    let days = secs.div_euclid(86_400);
    let tod = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    // Sized exactly (C1 N-1): the line is kept as it is, and `format!`'s doubling would leave
    // up to its length again unused. "YYYY-MM-DD HH:MM:SS.mmm [" is 25 bytes, "] " 2.
    let tag = level.tag();
    let mut line = String::with_capacity(27 + tag.len() + message.len());
    let _ = write!(
        line,
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}.{ms:03} [{tag}] {message}",
        tod / 3600,
        tod % 3600 / 60,
        tod % 60,
    );
    line
}

/// Days since 1970-01-01 to (year, month, day), proleptic Gregorian (Hinnant's algorithm).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}
