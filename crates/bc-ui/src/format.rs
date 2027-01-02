//! Numbers, times and paths as the window writes them.

use bc_proto::{Millis, Worktree};
use chrono::{DateTime, Datelike as _, Local, NaiveDateTime, Offset as _, TimeZone, Utc};

pub fn now() -> Millis {
    Utc::now().timestamp_millis()
}

/// How long something that ended took: "3.2s", "59s", "5m 34s", "1h 12m".
pub fn took(ms: Millis) -> String {
    match ms.max(0) {
        ms @ 0..=9_949 => format!("{}.{}s", (ms + 50) / 1000, (ms + 50) / 100 % 10),
        ms => running(ms),
    }
}

/// The same for something that still counts, so in whole seconds.
pub fn running(ms: Millis) -> String {
    let s = ms.max(0) / 1000;
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m {}s", s / 60, s % 60),
        3600..86_400 => format!("{}h {}m", s / 3600, s / 60 % 60),
        _ => format!("{}d {}h", s / 86_400, s / 3600 % 24),
    }
}

/// The time beside a call. Short calls have no label.
pub fn call_time(at: Millis, end: Option<Millis>, now: Millis, active: bool) -> Option<String> {
    if at == 0 || end == Some(0) {
        return None;
    }
    if active {
        return Some(running(now.saturating_sub(at)));
    }
    let ms = end?.saturating_sub(at);
    (ms >= 1000).then(|| took(ms))
}

/// One unit, for lists: "now", "5m", "3h", "2d".
pub fn age(ms: Millis) -> String {
    let m = ms.max(0) / 60_000;
    match m {
        0 => "now".into(),
        1..60 => format!("{m}m"),
        60..1440 => format!("{}h", m / 60),
        _ => format!("{}d", m / 1440),
    }
}

/// "14:32" today, "Mon 14:32" up to six days away, "24 Dec 14:32" beyond.
pub fn clock(at: Millis, now: Millis) -> String {
    if at == 0 {
        return String::new();
    }
    clock_in(&Local, at, now)
}

/// "Today", "Yesterday", "Monday" up to six days ago, "24 December" beyond, and then with the year.
pub fn day(at: Millis, now: Millis) -> String {
    day_in(&Local, at, now)
}

fn day_in(zone: &impl TimeZone, at: Millis, now: Millis) -> String {
    let (Some(at), Some(now)) = (local(zone, at), local(zone, now)) else {
        return String::new();
    };
    let format = match (now.date() - at.date()).num_days() {
        ..=0 => "Today",
        1 => "Yesterday",
        2..=6 => "%A",
        _ if at.year() == now.year() => "%-d %B",
        _ => "%-d %B %Y",
    };
    at.format(format).to_string()
}

fn local(zone: &impl TimeZone, ms: Millis) -> Option<NaiveDateTime> {
    let utc = DateTime::from_timestamp_millis(ms)?.naive_utc();
    utc.checked_add_offset(zone.offset_from_utc_datetime(&utc).fix())
}

fn clock_in(zone: &impl TimeZone, at: Millis, now: Millis) -> String {
    let (Some(at), Some(now)) = (local(zone, at), local(zone, now)) else {
        return String::new();
    };
    let days = (at.date() - now.date()).num_days().abs();
    let format = match days {
        0 => "%H:%M",
        1..=6 => "%a %H:%M",
        _ => "%-d %b %H:%M",
    };
    at.format(format).to_string()
}

/// "1,204"
pub fn count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// "1 file", "1,204 files"
pub fn counted(n: u64, one: &str) -> String {
    let s = if n == 1 { "" } else { "s" };
    format!("{} {one}{s}", count(n))
}

/// "840", "12k", "1.2M"
pub fn tokens(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..999_500 => format!("{}k", (n + 500) / 1000),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

/// "840 bytes", "84 KB", "1.2 MB"
pub fn bytes(n: u64) -> String {
    match n {
        0..1024 => counted(n, "byte"),
        1024..1_048_064 => format!("{} KB", (n + 512) / 1024),
        _ => format!("{:.1} MB", n as f64 / 1_048_576.),
    }
}

/// What a worktree has checked out, for the person.
pub fn branch(worktree: &Worktree) -> &str {
    worktree.branch.as_deref().unwrap_or("No branch")
}

/// Whether it is a path from the top, which on Windows is a drive.
pub fn is_whole(path: &str) -> bool {
    path.starts_with('/') || has_drive(path)
}

/// `C:/`
pub fn has_drive(path: &str) -> bool {
    cfg!(windows)
        && matches!(path.as_bytes(), [drive, b':', b'/', ..] if drive.is_ascii_alphabetic())
}

/// The path with `~` for the person's home directory.
pub fn short_path(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    match path.strip_prefix(&home) {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with('/')) => {
            format!("~{rest}")
        }
        _ => path.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: Millis = 60_000;
    const HOUR: Millis = 60 * MIN;
    const DAY: Millis = 24 * HOUR;

    #[test]
    fn durations() {
        let all = [
            -5,
            0,
            3_240,
            9_949,
            9_950,
            59_999,
            5 * MIN + 34_000,
            HOUR + 12 * MIN,
            DAY + HOUR,
        ];
        let took_all = [
            "0.0s", "0.0s", "3.2s", "9.9s", "9s", "59s", "5m 34s", "1h 12m", "1d 1h",
        ];
        assert_eq!(all.map(took), took_all);
        assert_eq!(running(3_999), "3s");
        assert_eq!(
            [0, MIN, 59 * MIN, HOUR, 47 * HOUR, 9 * DAY].map(age),
            ["now", "1m", "59m", "1h", "1d", "9d"]
        );
    }

    #[test]
    fn clocks_name_the_day_when_it_is_another() {
        // Thursday 2026-12-24 12:00 UTC.
        let now = 1_798_113_600_000;
        let at = |ms| clock_in(&Utc, now + ms, now);
        assert_eq!(at(2 * HOUR), "14:00");
        assert_eq!(at(13 * HOUR), "Fri 01:00");
        assert_eq!(at(-DAY), "Wed 12:00");
        assert_eq!(at(7 * DAY), "31 Dec 12:00");
    }

    #[test]
    fn days_have_a_name_while_they_are_near() {
        // Saturday 2027-01-02 12:00 UTC.
        let now = 1_798_891_200_000;
        let at = |ms| day_in(&Utc, now - ms, now);
        assert_eq!([-HOUR, 0, 12 * HOUR].map(at), ["Today"; 3]);
        assert_eq!([13 * HOUR, DAY].map(at), ["Yesterday"; 2]);
        assert_eq!([2 * DAY, 6 * DAY].map(at), ["Thursday", "Sunday"]);
        assert_eq!(at(9 * DAY), "24 December 2026");
        assert_eq!(day_in(&Utc, now, now + 30 * DAY), "2 January");
        assert_eq!(day_in(&Utc, i64::MAX, now), "");
    }

    #[test]
    fn clocks_skip_times_outside_the_local_range() {
        assert_eq!(clock(0, 1234), "");
        for (hours, last) in [(-1, "31 Dec 22:59"), (1, "")] {
            let zone = chrono::FixedOffset::east_opt(hours * 3600).unwrap();
            for ms in [i64::MIN, i64::MAX] {
                assert_eq!(clock_in(&zone, ms, 0), "");
                assert_eq!(clock_in(&zone, 0, ms), "");
            }
            assert_eq!(clock_in(&zone, 8_210_266_876_799_999, 0), last);
        }
    }

    #[test]
    fn a_commit_without_a_branch_has_a_name_too() {
        let mut worktree = Worktree {
            branch: Some("fix-it".into()),
            base: None,
            folder: String::new(),
            removed: false,
        };
        assert_eq!(branch(&worktree), "fix-it");
        worktree.branch = None;
        assert_eq!(branch(&worktree), "No branch");
    }

    #[test]
    fn amounts() {
        assert_eq!(
            [0, 999, 1_204, 1_234_567].map(count),
            ["0", "999", "1,204", "1,234,567"]
        );
        assert_eq!([1, 2].map(|n| counted(n, "file")), ["1 file", "2 files"]);
        assert_eq!([840, 83_600, 1_200_000].map(tokens), ["840", "84k", "1.2M"]);
        assert_eq!(
            [1, 86_016, 1_258_291].map(bytes),
            ["1 byte", "84 KB", "1.2 MB"]
        );
    }
}
