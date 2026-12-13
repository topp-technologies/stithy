//! Schedules: when something runs by itself, written as a 5-field cron
//! (`minute hour day-of-month month day-of-week`), in the server's time zone.
//!
//! Each field takes `*`, numbers, ranges (`1-5`), lists (`1,15`) and steps
//! (`*/15`, `9-17/2`); months and weekdays also take names (`jan`, `mon`).
//! As in cron, when both the day of the month and the day of the week are
//! limited, a day matching either one counts.

use jiff::civil::{Date, DateTime, Time};
use jiff::tz::TimeZone;
use jiff::{ToSpan, Zoned};

/// A parsed schedule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schedule {
    source: String,
    minutes: u64,
    hours: u32,
    days: u32,
    months: u16,
    weekdays: u8,
    /// The day of the month was limited (not `*`).
    days_limited: bool,
    /// The day of the week was limited (not `*`).
    weekdays_limited: bool,
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
const WEEKDAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

/// How far ahead `next_after` looks before it gives up (e.g. `0 0 30 2 *`).
const SEARCH_YEARS: i16 = 8;

impl Schedule {
    /// Parses a 5-field cron; the error says what's wrong in words.
    pub fn parse(source: &str) -> Result<Self, String> {
        let source = source.trim();
        let fields: Vec<&str> = source.split_whitespace().collect();
        if fields.len() != 5 {
            return Err(format!(
                "a schedule has 5 fields (minute hour day month weekday), this has {}",
                fields.len()
            ));
        }
        let minutes = field(fields[0], "minute", 0, 59, &[])?;
        let hours = field(fields[1], "hour", 0, 23, &[])?;
        let days = field(fields[2], "day of the month", 1, 31, &[])?;
        let months = field(fields[3], "month", 1, 12, &MONTHS)?;
        // 7 is Sunday too.
        let weekdays = field(fields[4], "weekday", 0, 7, &WEEKDAYS)?;
        let weekdays = (weekdays | (weekdays >> 7)) & 0x7f;
        let schedule = Self {
            source: fields.join(" "),
            minutes,
            hours: u32::try_from(hours).unwrap_or(u32::MAX),
            days: u32::try_from(days).unwrap_or(u32::MAX),
            months: u16::try_from(months).unwrap_or(u16::MAX),
            weekdays: u8::try_from(weekdays).unwrap_or(u8::MAX),
            days_limited: fields[2] != "*",
            weekdays_limited: fields[4] != "*",
        };
        if schedule
            .next_after(&Zoned::now().with_time_zone(TimeZone::UTC))
            .is_none()
        {
            return Err("this schedule never runs (no such date)".to_owned());
        }
        Ok(schedule)
    }

    /// The schedule as written (fields separated by single spaces).
    pub fn source(&self) -> &str {
        &self.source
    }

    fn day_matches(&self, date: Date) -> bool {
        let day = self.days & (1 << date.day()) != 0;
        let weekday = self.weekdays & (1 << date.weekday().to_sunday_zero_offset()) != 0;
        match (self.days_limited, self.weekdays_limited) {
            (true, true) => day || weekday,
            (true, false) => day,
            (false, true) => weekday,
            (false, false) => true,
        }
    }

    /// The first time after `after` (strictly) that the schedule gives, in
    /// `after`'s time zone. A time that a clock change skips runs at the same
    /// wall time after the change; one it repeats runs once. None when there
    /// is no such time within years (e.g. the 30th of February).
    pub fn next_after(&self, after: &Zoned) -> Option<Zoned> {
        let tz = after.time_zone();
        let start = after.datetime();
        let mut at = DateTime::from_parts(start.date(), Time::new(start.hour(), start.minute(), 0, 0).ok()?)
            .checked_add(1.minute())
            .ok()?;
        let limit = start.date().checked_add(i32::from(SEARCH_YEARS).years()).ok()?;
        while at.date() <= limit {
            if self.months & (1 << at.month()) == 0 {
                at = at
                    .date()
                    .first_of_month()
                    .checked_add(1.month())
                    .ok()?
                    .to_datetime(Time::midnight());
                continue;
            }
            if !self.day_matches(at.date()) {
                at = at.date().checked_add(1.day()).ok()?.to_datetime(Time::midnight());
                continue;
            }
            if self.hours & (1 << at.hour()) == 0 {
                at = DateTime::from_parts(at.date(), Time::new(at.hour(), 0, 0, 0).ok()?)
                    .checked_add(1.hour())
                    .ok()?;
                continue;
            }
            if self.minutes & (1 << at.minute()) == 0 {
                at = at.checked_add(1.minute()).ok()?;
                continue;
            }
            // A wall time a clock change repeats maps to its first instant,
            // which may already be past.
            if let Ok(zoned) = tz.to_zoned(at)
                && zoned > *after
            {
                return Some(zoned);
            }
            at = at.checked_add(1.minute()).ok()?;
        }
        None
    }

    /// The next `n` times after `after`.
    pub fn next_n(&self, after: &Zoned, n: usize) -> Vec<Zoned> {
        let mut out = Vec::with_capacity(n);
        let mut from = after.clone();
        while out.len() < n {
            let Some(next) = self.next_after(&from) else { break };
            from = next.clone();
            out.push(next);
        }
        out
    }

    /// In words, e.g. "Weekdays at 09:00"; the cron itself for what has no
    /// short description.
    pub fn describe(&self) -> String {
        let f: Vec<&str> = self.source.split(' ').collect();
        let (min, hour, day, month, weekday) = (f[0], f[1], f[2], f[3], f[4]);
        let num = |s: &str| s.parse::<u32>().ok();
        let every = |s: &str| s.strip_prefix("*/").and_then(num);
        if month != "*" || (day != "*" && weekday != "*") {
            return format!("At “{}”", self.source);
        }
        // Every N minutes, every hour at :MM, every N hours.
        if day == "*" && weekday == "*" {
            match (min, hour) {
                ("*", "*") => return "Every minute".to_owned(),
                (m, "*") if every(m).is_some() => return plural("Every", every(m), "minute"),
                (m, "*") if num(m).is_some() => return format!("Every hour at :{:02}", num(m).unwrap_or(0)),
                (m, h) if num(m) == Some(0) && every(h).is_some() => return plural("Every", every(h), "hour"),
                _ => {}
            }
        }
        let (Some(m), Some(h)) = (num(min), num(hour)) else {
            return format!("At “{}”", self.source);
        };
        let at = format!("at {h:02}:{m:02}");
        match (day, weekday) {
            ("*", "*") => format!("Daily {at}"),
            ("*", "1-5" | "mon-fri") => format!("Weekdays {at}"),
            ("*", "0,6" | "6,0" | "sat,sun" | "sun,sat") => format!("Weekends {at}"),
            ("*", w) => match weekday_name(w) {
                Some(name) => format!("{name}s {at}"),
                None => format!("At “{}”", self.source),
            },
            (d, "*") if num(d).is_some() => format!("Monthly on the {} {at}", ordinal(num(d).unwrap_or(1))),
            _ => format!("At “{}”", self.source),
        }
    }
}

fn plural(prefix: &str, n: Option<u32>, unit: &str) -> String {
    match n {
        Some(1) | None => format!("{prefix} {unit}"),
        Some(n) => format!("{prefix} {n} {unit}s"),
    }
}

fn weekday_name(s: &str) -> Option<&'static str> {
    const NAMES: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    let i = match s.parse::<usize>() {
        Ok(7) => 0,
        Ok(i) => i,
        Err(_) => WEEKDAYS.iter().position(|w| s.eq_ignore_ascii_case(w))?,
    };
    NAMES.get(i).copied()
}

fn ordinal(n: u32) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

/// One field's values as bits (bit `v` set for value `v`).
fn field(text: &str, what: &str, lo: u32, hi: u32, names: &[&str]) -> Result<u64, String> {
    let value = |s: &str| -> Result<u32, String> {
        if let Some(i) = names.iter().position(|n| s.eq_ignore_ascii_case(n)) {
            // Months count from 1, weekdays from 0.
            return Ok(u32::try_from(i).unwrap_or(0) + lo);
        }
        let v: u32 = s.parse().map_err(|_| format!("the {what} “{s}” isn't a number"))?;
        if v < lo || v > hi {
            return Err(format!("the {what} {v} isn't between {lo} and {hi}"));
        }
        Ok(v)
    };
    let mut bits = 0u64;
    for part in text.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((r, s)) => {
                let step: u32 = s
                    .parse()
                    .map_err(|_| format!("the step “{s}” of the {what} isn't a number"))?;
                if step == 0 {
                    return Err(format!("the step of the {what} can't be 0"));
                }
                (r, step)
            }
            None => (part, 1),
        };
        let (from, to) = if range == "*" {
            (lo, hi)
        } else if let Some((a, b)) = range.split_once('-') {
            let (a, b) = (value(a)?, value(b)?);
            if a > b {
                return Err(format!("the {what} range {a}-{b} runs backwards"));
            }
            (a, b)
        } else {
            let v = value(range)?;
            // `5/15`: from 5 on, every 15.
            (v, if step > 1 { hi } else { v })
        };
        let mut v = from;
        while v <= to {
            bits |= 1 << v;
            v += step;
        }
    }
    Ok(bits)
}

/// The server's time zone: `name` (an IANA name, e.g. `Europe/Berlin`) when
/// given, else the system's.
pub fn time_zone(name: Option<&str>) -> Result<TimeZone, String> {
    match name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(name) => TimeZone::get(name).map_err(|e| format!("unknown time zone “{name}”: {e}")),
        None => Ok(TimeZone::system()),
    }
}

/// A time zone's name for people, e.g. `Europe/Berlin` (else its offset now).
pub fn zone_name(tz: &TimeZone) -> String {
    tz.iana_name().map_or_else(
        || Zoned::now().with_time_zone(tz.clone()).offset().to_string(),
        str::to_owned,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(tz: &str, s: &str) -> Zoned {
        let dt: DateTime = s.parse().unwrap();
        TimeZone::get(tz).unwrap().to_zoned(dt).unwrap()
    }

    fn next(cron: &str, tz: &str, from: &str) -> String {
        Schedule::parse(cron)
            .unwrap()
            .next_after(&at(tz, from))
            .unwrap()
            .strftime("%Y-%m-%d %H:%M %Z")
            .to_string()
    }

    #[test]
    fn every_fifteen_minutes() {
        assert_eq!(next("*/15 * * * *", "UTC", "2026-03-01 10:07"), "2026-03-01 10:15 UTC");
        assert_eq!(next("*/15 * * * *", "UTC", "2026-03-01 10:45"), "2026-03-01 11:00 UTC");
        // Strictly after.
        assert_eq!(next("*/15 * * * *", "UTC", "2026-03-01 10:15"), "2026-03-01 10:30 UTC");
    }

    #[test]
    fn lists_ranges_and_names() {
        assert_eq!(
            next("0 9 * * mon-fri", "UTC", "2026-11-13 10:00"),
            "2026-11-16 09:00 UTC"
        );
        assert_eq!(next("30 8,17 * * *", "UTC", "2026-11-13 09:00"), "2026-11-13 17:30 UTC");
        assert_eq!(
            next("0 0 1 jan,jul *", "UTC", "2026-02-01 00:00"),
            "2026-07-01 00:00 UTC"
        );
        assert_eq!(next("0 12 * * 7", "UTC", "2026-11-12 00:00"), "2026-11-15 12:00 UTC");
        assert_eq!(next("5/20 * * * *", "UTC", "2026-11-12 00:30"), "2026-11-12 00:45 UTC");
    }

    #[test]
    fn day_of_month_or_weekday() {
        // The 13th (a Friday in November 2026), or any Monday.
        assert_eq!(next("0 0 13 * 1", "UTC", "2026-11-10 00:00"), "2026-11-13 00:00 UTC");
        assert_eq!(next("0 0 13 * 1", "UTC", "2026-11-14 00:00"), "2026-11-16 00:00 UTC");
    }

    #[test]
    fn leap_days() {
        assert_eq!(next("0 0 29 2 *", "UTC", "2026-03-01 00:00"), "2028-02-29 00:00 UTC");
    }

    #[test]
    fn daylight_saving_changes() {
        // Spring forward: 02:30 doesn't exist on 2026-03-29 in Berlin.
        assert_eq!(
            next("30 2 * * *", "Europe/Berlin", "2026-03-29 00:00"),
            "2026-03-29 03:30 CEST"
        );
        // Fall back: 02:30 happens twice on 2026-10-25; it runs once.
        let s = Schedule::parse("30 2 * * *").unwrap();
        let first = s.next_after(&at("Europe/Berlin", "2026-10-25 00:00")).unwrap();
        assert_eq!(first.strftime("%H:%M %Z").to_string(), "02:30 CEST");
        let second = s.next_after(&first).unwrap();
        assert_eq!(second.strftime("%Y-%m-%d %H:%M").to_string(), "2026-10-26 02:30");
        // Each wall time once: the repeated hour isn't run twice.
        let hourly = Schedule::parse("0 * * * *").unwrap();
        let runs = hourly.next_n(&at("Europe/Berlin", "2026-10-25 01:30"), 3);
        let shown: Vec<_> = runs.iter().map(|z| z.strftime("%H:%M %Z").to_string()).collect();
        assert_eq!(shown, ["02:00 CEST", "03:00 CET", "04:00 CET"]);
    }

    #[test]
    fn bad_schedules_say_why() {
        assert!(Schedule::parse("* * * *").unwrap_err().contains("5 fields"));
        assert!(Schedule::parse("60 * * * *").unwrap_err().contains("between 0 and 59"));
        assert!(Schedule::parse("*/0 * * * *").unwrap_err().contains("can't be 0"));
        assert!(Schedule::parse("x * * * *").unwrap_err().contains("isn't a number"));
        assert!(Schedule::parse("5-1 * * * *").unwrap_err().contains("backwards"));
        assert!(Schedule::parse("0 0 30 2 *").unwrap_err().contains("never runs"));
    }

    #[test]
    fn descriptions() {
        let d = |s: &str| Schedule::parse(s).unwrap().describe();
        assert_eq!(d("*/15 * * * *"), "Every 15 minutes");
        assert_eq!(d("5 * * * *"), "Every hour at :05");
        assert_eq!(d("0 */2 * * *"), "Every 2 hours");
        assert_eq!(d("0 9 * * *"), "Daily at 09:00");
        assert_eq!(d("0 9 * * 1-5"), "Weekdays at 09:00");
        assert_eq!(d("30 7 * * mon"), "Mondays at 07:30");
        assert_eq!(d("0 6 1 * *"), "Monthly on the 1st at 06:00");
        assert_eq!(d("0 6 1 3 *"), "At “0 6 1 3 *”");
    }
}
