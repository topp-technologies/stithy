//! What the budgets share (a project's and a task's, and each person's):
//! calendar months in the server's time zone, how much of a limit is
//! used, and whether that is news to tell people.

use jiff::ToSpan;
use jiff::tz::TimeZone;

pub use stithy_core::usage::dollars;

/// Share of a limit at which the early warning goes out.
pub const WARN_AT: f64 = 0.8;

/// How much of a limit is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Under,
    Most,
    Reached,
}

impl Level {
    pub fn of(spent: f64, limit: f64) -> Self {
        if spent >= limit {
            Self::Reached
        } else if spent >= limit * WARN_AT {
            Self::Most
        } else {
            Self::Under
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Under => "under",
            Self::Most => "most",
            Self::Reached => "reached",
        }
    }
}

/// Dollars as whole nanodollars, to compare limits exactly.
pub fn nanos(usd: f64) -> i64 {
    (usd * 1e9).round() as i64
}

/// Whether to tell about `level` at `limit`, given what was told before
/// (`level:limit_nanos`): a higher level, or another limit.
pub fn news(told: Option<&str>, level: Level, limit: f64) -> bool {
    if level == Level::Under {
        return false;
    }
    let Some((was, at)) = told.and_then(|t| t.split_once(':')) else {
        return true;
    };
    let was = match was {
        "reached" => Level::Reached,
        "most" => Level::Most,
        _ => Level::Under,
    };
    at != nanos(limit).to_string() || level > was
}

/// What to keep as told for `level` at `limit`.
pub fn told_value(level: Level, limit: f64) -> String {
    format!("{}:{}", level.name(), nanos(limit))
}

/// A calendar month in a time zone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Month {
    /// Its first second and the next month's (unix seconds).
    pub start: i64,
    pub next: i64,
    /// e.g. "2026-11".
    pub key: String,
    /// The next month's first day, e.g. "2026-12-01".
    pub next_day: String,
    /// The same for people, e.g. "Dec 1".
    pub next_label: String,
}

/// The month `now` is in, in the zone named `zone` (the server's, as
/// `timers.zone` gives it; UTC when it isn't known).
pub fn month_of(now: i64, zone: &str) -> Month {
    let zone = TimeZone::get(zone).unwrap_or(TimeZone::UTC);
    let today = jiff::Timestamp::from_second(now)
        .unwrap_or(jiff::Timestamp::UNIX_EPOCH)
        .to_zoned(zone.clone())
        .date();
    let first = today.first_of_month();
    let following = first.checked_add(1.month()).unwrap_or(first);
    let at = |d: jiff::civil::Date| d.to_zoned(zone.clone()).map_or(0, |z| z.timestamp().as_second());
    Month {
        start: at(first),
        next: at(following),
        key: format!("{}-{:02}", first.year(), first.month()),
        next_day: following.to_string(),
        next_label: following.strftime("%b %-d").to_string(),
    }
}

/// An amount a limit may be: above $0, at most a million; none is no limit.
pub fn limit(value: Option<f64>, what: &str) -> Result<Option<f64>, String> {
    match value {
        Some(v) if !v.is_finite() || v <= 0.0 => Err(format!("{what} must be above $0")),
        Some(v) if v > 1_000_000.0 => Err(format!("{what} must be at most $1,000,000")),
        v => Ok(v),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_and_news() {
        assert_eq!(Level::of(0.79, 1.0), Level::Under);
        assert_eq!(Level::of(0.8, 1.0), Level::Most);
        assert_eq!(Level::of(1.0, 1.0), Level::Reached);
        assert!(!news(None, Level::Under, 1.0));
        assert!(news(None, Level::Most, 1.0));
        let most = told_value(Level::Most, 1.0);
        assert!(!news(Some(&most), Level::Most, 1.0));
        assert!(news(Some(&most), Level::Reached, 1.0));
        // Another limit is news again.
        assert!(news(Some(&most), Level::Most, 2.0));
        let reached = told_value(Level::Reached, 1.0);
        assert!(!news(Some(&reached), Level::Most, 1.0));
    }

    #[test]
    fn months_are_the_zones() {
        // 2026-11-30 23:30 UTC is already December in Berlin.
        let at = 1_796_081_400;
        let utc = month_of(at, "UTC");
        assert_eq!(
            (utc.key.as_str(), utc.next_day.as_str(), utc.next_label.as_str()),
            ("2026-11", "2026-12-01", "Dec 1")
        );
        let berlin = month_of(at, "Europe/Berlin");
        assert_eq!(berlin.key, "2026-12");
        assert_eq!(berlin.start, 1_796_079_600);
        assert_eq!(month_of(at, "Nowhere/Else").key, "2026-11");
    }

    #[test]
    fn limits_are_above_zero() {
        assert_eq!(limit(None, "A"), Ok(None));
        assert_eq!(limit(Some(5.0), "A"), Ok(Some(5.0)));
        assert!(limit(Some(0.0), "The limit").unwrap_err().contains("above $0"));
        assert!(limit(Some(2e6), "The limit").unwrap_err().contains("at most"));
    }
}
