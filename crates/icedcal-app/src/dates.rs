//! Date helpers and the formats the design specifies. Weekday index 0 is Monday.
//!
//! Everything here is wall-clock (`NaiveDate` / `NaiveDateTime`) in the user's zone.
//! Days are added by calendar arithmetic, never by adding 86 400 seconds.

use chrono::{Datelike, Days, Duration, Months, NaiveDate, NaiveDateTime, NaiveTime, Timelike};

pub const WD_LONG: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
pub const WD_SHORT: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
pub const WD_LETTER: [&str; 7] = ["M", "T", "W", "T", "F", "S", "S"];
pub const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
pub const MON_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Weekday index, 0 = Monday.
pub fn wd(d: NaiveDate) -> usize {
    d.weekday().num_days_from_monday() as usize
}

pub fn add_days(d: NaiveDate, n: i64) -> NaiveDate {
    if n >= 0 {
        d.checked_add_days(Days::new(n as u64)).unwrap_or(d)
    } else {
        d.checked_sub_days(Days::new(n.unsigned_abs())).unwrap_or(d)
    }
}

/// Whole days from `a` to `b`.
pub fn day_diff(a: NaiveDate, b: NaiveDate) -> i64 {
    (b - a).num_days()
}

pub fn first_of_month(d: NaiveDate) -> NaiveDate {
    d.with_day(1).unwrap_or(d)
}

/// The first of the month `n` months after the month of `d`.
pub fn add_months(d: NaiveDate, n: i32) -> NaiveDate {
    let first = first_of_month(d);
    if n >= 0 {
        first.checked_add_months(Months::new(n as u32))
    } else {
        first.checked_sub_months(Months::new(n.unsigned_abs()))
    }
    .unwrap_or(first)
}

pub fn days_in_month(d: NaiveDate) -> u32 {
    let next = add_months(d, 1);
    (next - first_of_month(d)).num_days() as u32
}

/// The week start (`week_start` 0 = Monday) on or before `d`.
pub fn start_of_week(d: NaiveDate, week_start: usize) -> NaiveDate {
    let back = (wd(d) + 7 - week_start) % 7;
    add_days(d, -(back as i64))
}

/// ISO 8601 week number.
pub fn iso_week(d: NaiveDate) -> u32 {
    d.iso_week().week()
}

pub fn minutes_of(t: NaiveDateTime) -> i64 {
    (t.hour() * 60 + t.minute()) as i64
}

/// `day` at `minutes` past midnight; minutes outside 0..1440 roll into other days.
pub fn at_minutes(day: NaiveDate, minutes: i64) -> NaiveDateTime {
    day.and_time(NaiveTime::MIN) + Duration::minutes(minutes)
}

pub fn start_of_day(d: NaiveDate) -> NaiveDateTime {
    d.and_time(NaiveTime::MIN)
}

/// "09:30", or "9:30 am" on a 12-hour clock.
pub fn fmt_time(t: NaiveDateTime, h24: bool) -> String {
    fmt_minutes(minutes_of(t), h24)
}

pub fn fmt_minutes(m: i64, h24: bool) -> String {
    let (h, mm) = (m.rem_euclid(1440) / 60, m.rem_euclid(60));
    if h24 {
        format!("{h:02}:{mm:02}")
    } else {
        let h12 = if h % 12 == 0 { 12 } else { h % 12 };
        format!("{h12}:{mm:02} {}", if h < 12 { "am" } else { "pm" })
    }
}

/// An hour label in the gutter: "07:00", or "7 am".
pub fn fmt_hour(hour: u32, h24: bool) -> String {
    if h24 {
        format!("{hour:02}:00")
    } else {
        let h12 = if hour.is_multiple_of(12) {
            12
        } else {
            hour % 12
        };
        format!("{h12} {}", if hour < 12 { "am" } else { "pm" })
    }
}

/// "Sat 12 Dec 2026".
pub fn fmt_date(d: NaiveDate) -> String {
    format!(
        "{} {} {} {}",
        WD_SHORT[wd(d)],
        d.day(),
        MON_SHORT[d.month0() as usize],
        d.year()
    )
}

/// "Thursday, 10 December 2026".
pub fn fmt_date_long(d: NaiveDate) -> String {
    format!(
        "{}, {} {} {}",
        WD_LONG[wd(d)],
        d.day(),
        MONTHS[d.month0() as usize],
        d.year()
    )
}

/// "December 2026".
pub fn fmt_month(d: NaiveDate) -> String {
    format!("{} {}", MONTHS[d.month0() as usize], d.year())
}

/// The toolbar title for a run of visible days.
pub fn fmt_period(first: NaiveDate, last: NaiveDate) -> String {
    if first == last {
        return fmt_date_long(first);
    }
    let (m0, m1) = (
        MON_SHORT[first.month0() as usize],
        MON_SHORT[last.month0() as usize],
    );
    if first.year() != last.year() {
        format!("{m0} {} – {m1} {}", first.year(), last.year())
    } else if first.month() != last.month() {
        format!("{m0} – {m1} {}", last.year())
    } else {
        fmt_month(first)
    }
}

/// "Sat 12 Dec".
pub fn fmt_day(d: NaiveDate) -> String {
    format!(
        "{} {} {}",
        WD_SHORT[wd(d)],
        d.day(),
        MON_SHORT[d.month0() as usize]
    )
}

/// When a task is due: "Sat 12 Dec, 17:00", or "Sat 12 Dec" for a date.
pub fn fmt_due(due: NaiveDateTime, all_day: bool, h24: bool) -> String {
    if all_day {
        fmt_day(due.date())
    } else {
        format!("{}, {}", fmt_day(due.date()), fmt_time(due, h24))
    }
}

/// "Sat 12 Dec, 10:00 – 11:30", "Sat 12 Dec, all day", "Fri 11 Dec 22:00 – Sat 12 Dec 01:00".
pub fn fmt_when(start: NaiveDateTime, end: NaiveDateTime, all_day: bool, h24: bool) -> String {
    let dm = |d: NaiveDate| {
        format!(
            "{} {} {}",
            WD_SHORT[wd(d)],
            d.day(),
            MON_SHORT[d.month0() as usize]
        )
    };
    if all_day {
        let last = add_days(end.date(), -1).max(start.date());
        return if last == start.date() {
            format!("{}, all day", dm(start.date()))
        } else {
            format!("{} – {}, all day", dm(start.date()), dm(last))
        };
    }
    if start.date() == end.date() {
        format!(
            "{}, {} – {}",
            dm(start.date()),
            fmt_time(start, h24),
            fmt_time(end, h24)
        )
    } else {
        format!(
            "{} {} – {} {}",
            dm(start.date()),
            fmt_time(start, h24),
            dm(end.date()),
            fmt_time(end, h24)
        )
    }
}

/// What a person types into a time field: "9", "930", "9:30", "21.15", "9pm", "9:30 am".
/// Minutes since midnight, or `None`.
pub fn parse_time(text: &str) -> Option<i64> {
    let s = text.trim().to_ascii_lowercase();
    let (body, meridiem) = if let Some(b) = s.strip_suffix("am").or_else(|| s.strip_suffix('a')) {
        (b.trim_end(), Some(false))
    } else if let Some(b) = s.strip_suffix("pm").or_else(|| s.strip_suffix('p')) {
        (b.trim_end(), Some(true))
    } else {
        (s.as_str(), None)
    };
    let all_digits = |x: &str| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit());
    let (h, m): (&str, &str) = if let Some(i) = body.find([':', '.']) {
        (&body[..i], &body[i + 1..])
    } else {
        match body.len() {
            1 | 2 => (body, ""),
            3 => (&body[..1], &body[1..]),
            4 => (&body[..2], &body[2..]),
            _ => return None,
        }
    };
    if !all_digits(h) || h.len() > 2 || !(m.is_empty() || (m.len() == 2 && all_digits(m))) {
        return None;
    }
    let mut hour: i64 = h.parse().ok()?;
    let minute: i64 = if m.is_empty() { 0 } else { m.parse().ok()? };
    if let Some(pm) = meridiem {
        if !(1..=12).contains(&hour) {
            return None;
        }
        hour = hour % 12 + if pm { 12 } else { 0 };
    }
    if hour > 23 || minute > 59 {
        return None;
    }
    Some(hour * 60 + minute)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn formats() {
        assert_eq!(fmt_date(d("2026-12-12")), "Sat 12 Dec 2026");
        assert_eq!(fmt_date_long(d("2026-12-10")), "Thursday, 10 December 2026");
        assert_eq!(
            fmt_period(d("2026-12-07"), d("2026-12-13")),
            "December 2026"
        );
        assert_eq!(
            fmt_period(d("2026-12-28"), d("2027-01-03")),
            "Dec 2026 – Jan 2027"
        );
        assert_eq!(
            fmt_period(d("2026-11-30"), d("2026-12-06")),
            "Nov – Dec 2026"
        );
        assert_eq!(fmt_minutes(9 * 60 + 5, true), "09:05");
        assert_eq!(fmt_minutes(0, false), "12:00 am");
        assert_eq!(fmt_minutes(13 * 60 + 30, false), "1:30 pm");
    }

    #[test]
    fn weeks_start_on_the_week_start() {
        assert_eq!(start_of_week(d("2026-12-12"), 0), d("2026-12-07"));
        assert_eq!(start_of_week(d("2026-12-12"), 6), d("2026-12-06"));
        assert_eq!(start_of_week(d("2026-12-07"), 0), d("2026-12-07"));
    }

    #[test]
    fn months() {
        assert_eq!(add_months(d("2026-12-31"), 1), d("2027-01-01"));
        assert_eq!(add_months(d("2026-03-15"), -1), d("2026-02-01"));
        assert_eq!(days_in_month(d("2028-02-10")), 29);
    }
}
