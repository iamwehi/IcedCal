//! Reminders as the editor shows them, and as `config.toml` writes the defaults.
//!
//! A [`Reminder`] is one VALARM in the terms a person picks: "15 minutes before" for a
//! timed event, "the day before at 09:00" for an all-day one. Alarms that do not fit
//! (from other apps: emails, fixed times, after the end, …) are kept as they are.
//!
//! An event's reminders count from its start, a task's from when it is due
//! (`RELATED=END`: RFC 5545 lets a trigger count from the start only when there is one,
//! and most tasks have just a due date). The `edge` arguments say which.

use chrono_tz::Tz;
use icedcal_core::{Action, Alarm, IcalDuration, Related, Trigger};

use crate::dates::{fmt_date, fmt_minutes, parse_time};
use crate::store::local_of;

const DAY: i64 = 86_400;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Unit {
    Minutes,
    Hours,
    Days,
    Weeks,
}

impl Unit {
    pub const ALL: [Unit; 4] = [Unit::Minutes, Unit::Hours, Unit::Days, Unit::Weeks];

    pub fn seconds(self) -> i64 {
        match self {
            Unit::Minutes => 60,
            Unit::Hours => 3600,
            Unit::Days => DAY,
            Unit::Weeks => 7 * DAY,
        }
    }

    pub fn word(self, n: u32) -> &'static str {
        match (self, n == 1) {
            (Unit::Minutes, true) => "minute",
            (Unit::Minutes, false) => "minutes",
            (Unit::Hours, true) => "hour",
            (Unit::Hours, false) => "hours",
            (Unit::Days, true) => "day",
            (Unit::Days, false) => "days",
            (Unit::Weeks, true) => "week",
            (Unit::Weeks, false) => "weeks",
        }
    }

    fn letter(self) -> char {
        match self {
            Unit::Minutes => 'm',
            Unit::Hours => 'h',
            Unit::Days => 'd',
            Unit::Weeks => 'w',
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Reminder {
    /// Timed events: this long before the start; 0 is at the start.
    Before { amount: u32, unit: Unit },
    /// All-day events: `days` before the day, at `minutes` after midnight.
    DayAt { days: u32, minutes: u32 },
    /// An alarm the editor cannot show, kept as it is.
    Kept(Alarm),
}

impl Reminder {
    pub fn minutes_before(n: u32) -> Self {
        Reminder::Before {
            amount: n,
            unit: Unit::Minutes,
        }
    }

    /// Read an alarm, for an all-day item or a timed one, counting from `edge`.
    pub fn from_alarm(alarm: &Alarm, all_day: bool, edge: Related) -> Self {
        let kept = || Reminder::Kept(alarm.clone());
        if !matches!(alarm.action(), Action::Display | Action::Audio) {
            return kept();
        }
        let Some(Trigger::Relative { offset, related }) = alarm.trigger() else {
            return kept();
        };
        if related != edge {
            return kept();
        }
        let o = offset.approx().num_seconds();
        if all_day {
            let days = -o.div_euclid(DAY);
            let rest = o.rem_euclid(DAY);
            if days < 0 || rest % 60 != 0 {
                return kept();
            }
            return Reminder::DayAt {
                days: days as u32,
                minutes: (rest / 60) as u32,
            };
        }
        if o > 0 {
            return kept();
        }
        let s = -o;
        if s == 0 {
            return Reminder::minutes_before(0);
        }
        // The largest unit that divides it exactly: 120 minutes reads as 2 hours.
        match Unit::ALL.iter().rev().find(|u| s % u.seconds() == 0) {
            Some(&unit) => Reminder::Before {
                amount: (s / unit.seconds()) as u32,
                unit,
            },
            None => kept(),
        }
    }

    pub fn trigger(&self, edge: Related) -> Option<Trigger> {
        let offset = match self {
            Reminder::Before { amount, unit } => {
                let n = *amount;
                let mut d = IcalDuration {
                    negative: n > 0,
                    ..Default::default()
                };
                match unit {
                    Unit::Minutes => d.minutes = n,
                    Unit::Hours => d.hours = n,
                    Unit::Days => d.days = n,
                    Unit::Weeks => d.weeks = n,
                }
                d
            }
            Reminder::DayAt { days, minutes } => {
                signed(-(*days as i64) * DAY + *minutes as i64 * 60)
            }
            Reminder::Kept(a) => return a.trigger(),
        };
        Some(Trigger::Relative {
            offset,
            related: edge,
        })
    }

    /// The alarm to save. An unchanged reminder gives back `original` untouched; a
    /// changed one keeps the rest of it (action, repeats, other apps' properties).
    pub fn to_alarm(&self, original: Option<&Alarm>, all_day: bool, edge: Related) -> Alarm {
        if let Reminder::Kept(a) = self {
            return a.clone();
        }
        let trigger = self.trigger(edge).expect("not kept");
        match original {
            Some(o) if Reminder::from_alarm(o, all_day, edge) == *self => o.clone(),
            Some(o) => {
                let mut a = o.clone();
                a.set_trigger(trigger);
                a
            }
            None => Alarm::display(trigger, "Reminder"),
        }
    }

    /// The same reminder for an event that became all-day (or stopped being).
    pub fn for_all_day(&self, all_day: bool) -> Reminder {
        match (self, all_day) {
            (Reminder::Before { amount, unit }, true) => {
                let s = *amount as i64 * unit.seconds();
                // Less than a day before becomes 09:00 on the day.
                Reminder::DayAt {
                    days: (s / DAY) as u32,
                    minutes: 9 * 60,
                }
            }
            (Reminder::DayAt { days, .. }, false) => match days {
                0 => Reminder::minutes_before(15),
                d if d % 7 == 0 => Reminder::Before {
                    amount: d / 7,
                    unit: Unit::Weeks,
                },
                d => Reminder::Before {
                    amount: *d,
                    unit: Unit::Days,
                },
            },
            _ => self.clone(),
        }
    }

    pub fn describe(&self, h24: bool, tz: Tz, edge: Related) -> String {
        match self {
            Reminder::Before { amount: 0, .. } if edge == Related::End => "When it is due".into(),
            Reminder::Before { amount: 0, .. } => "At the start".into(),
            Reminder::Before { amount, unit } => format!("{amount} {} before", unit.word(*amount)),
            Reminder::DayAt { days, minutes } => {
                format!(
                    "{} at {}",
                    days_phrase(*days),
                    fmt_minutes(*minutes as i64, h24)
                )
            }
            Reminder::Kept(a) => describe_alarm(a, h24, tz),
        }
    }
}

/// "On the day", "The day before", "3 days before", "1 week before".
pub fn days_phrase(days: u32) -> String {
    match days {
        0 => "On the day".into(),
        1 => "The day before".into(),
        d if d % 7 == 0 => {
            let w = d / 7;
            format!("{w} {} before", Unit::Weeks.word(w))
        }
        d => format!("{d} days before"),
    }
}

fn signed(secs: i64) -> IcalDuration {
    let a = secs.unsigned_abs() as i64;
    let mut d = IcalDuration::seconds(a % DAY);
    d.days = (a / DAY) as u32;
    d.negative = secs < 0;
    d
}

/// "1 day 2 hours", "15 minutes".
fn span(d: &IcalDuration) -> String {
    let parts = [
        (d.weeks, Unit::Weeks),
        (d.days, Unit::Days),
        (d.hours, Unit::Hours),
        (d.minutes, Unit::Minutes),
    ];
    let mut words: Vec<String> = parts
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, u)| format!("{n} {}", u.word(*n)))
        .collect();
    if d.seconds > 0 {
        words.push(format!("{} s", d.seconds));
    }
    words.join(" ")
}

/// Words for any alarm: "Email 1 hour before", "10 minutes after the end", "At Sat 12
/// Dec 2026 09:00".
pub fn describe_alarm(a: &Alarm, h24: bool, tz: Tz) -> String {
    let when = match a.trigger() {
        None => return "A reminder IcedCal cannot read".into(),
        Some(Trigger::Absolute(at)) => {
            let local = local_of(&icedcal_core::IcalTime::Utc(at), tz);
            format!(
                "at {} {}",
                fmt_date(local.date()),
                crate::dates::fmt_time(local, h24)
            )
        }
        Some(Trigger::Relative { offset, related }) => {
            let edge = match related {
                Related::Start => "the start",
                Related::End => "the end or due time",
            };
            if offset.is_zero() {
                format!("at {edge}")
            } else {
                format!(
                    "{} {} {edge}",
                    span(&offset),
                    if offset.negative { "before" } else { "after" }
                )
            }
        }
    };
    let what = match a.action() {
        Action::Display => "",
        Action::Audio => "Sound ",
        Action::Email => "Email ",
        Action::Other(_) => "Other reminder ",
    };
    let text = format!("{what}{when}");
    let mut chars = text.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

// -- defaults, as config.toml writes them -----------------------------------------------

/// `[reminders]` in config.toml.
#[derive(Clone, Debug, PartialEq)]
pub struct Defaults {
    /// Show a notification when a reminder is due.
    pub notify: bool,
    /// Added to new timed events.
    pub timed: Option<Reminder>,
    /// Added to new all-day events.
    pub all_day: Option<Reminder>,
}

impl Default for Defaults {
    fn default() -> Self {
        Defaults {
            notify: true,
            timed: Some(Reminder::minutes_before(15)),
            all_day: None,
        }
    }
}

impl Defaults {
    pub fn for_event(&self, all_day: bool) -> Option<&Reminder> {
        if all_day {
            self.all_day.as_ref()
        } else {
            self.timed.as_ref()
        }
    }
}

/// "none", or how long before: "0m", "10m", "1h", "2d", "1w".
pub fn parse_timed(s: &str) -> Result<Option<Reminder>, String> {
    let t = s.trim().to_ascii_lowercase();
    if t == "none" {
        return Ok(None);
    }
    let bad =
        || format!("\"{s}\" should be \"none\" or a length like \"10m\", \"1h\", \"1d\" or \"1w\"");
    let unit = match t.chars().last() {
        Some('m') => Unit::Minutes,
        Some('h') => Unit::Hours,
        Some('d') => Unit::Days,
        Some('w') => Unit::Weeks,
        _ => return Err(bad()),
    };
    let amount: u32 = t[..t.len() - 1].trim().parse().map_err(|_| bad())?;
    if amount > 999 {
        return Err(bad());
    }
    Ok(Some(Reminder::Before { amount, unit }))
}

/// "none", a time on the day ("09:00"), or days or weeks before at a time ("1d 18:00").
pub fn parse_all_day(s: &str) -> Result<Option<Reminder>, String> {
    let t = s.trim().to_ascii_lowercase();
    if t == "none" {
        return Ok(None);
    }
    let bad = || {
        format!(
            "\"{s}\" should be \"none\", a time like \"09:00\", or \"1d 09:00\" for a day before"
        )
    };
    let (days, time) = match t.split_once(char::is_whitespace) {
        Some((d, time)) => {
            let d = d.trim();
            let n: u32 = d[..d.len().saturating_sub(1)].parse().map_err(|_| bad())?;
            let days = match d.chars().last() {
                Some('d') => n,
                Some('w') => n * 7,
                _ => return Err(bad()),
            };
            (days, time.trim())
        }
        None => (0, t.as_str()),
    };
    let minutes = parse_time(time).ok_or_else(bad)?;
    if days > 999 {
        return Err(bad());
    }
    Ok(Some(Reminder::DayAt {
        days,
        minutes: minutes as u32,
    }))
}

/// What [`parse_timed`] / [`parse_all_day`] read back.
pub fn setting(r: Option<&Reminder>) -> String {
    match r {
        None | Some(Reminder::Kept(_)) => "none".into(),
        Some(Reminder::Before { amount, unit }) => format!("{amount}{}", unit.letter()),
        Some(Reminder::DayAt { days: 0, minutes }) => fmt_minutes(*minutes as i64, true),
        Some(Reminder::DayAt { days, minutes }) => {
            let d = if days % 7 == 0 {
                format!("{}w", days / 7)
            } else {
                format!("{days}d")
            };
            format!("{d} {}", fmt_minutes(*minutes as i64, true))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alarm(trigger: &str) -> Alarm {
        let ics = format!(
            "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:1\r\nDTSTART:20260101T090000Z\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\n{trigger}\r\nDESCRIPTION:x\r\nX-OTHER:keep\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
        );
        icedcal_core::CalendarObject::parse(&ics).unwrap().items[0]
            .alarms()
            .remove(0)
    }

    #[test]
    fn alarms_become_reminders_and_back() {
        let cases = [
            ("TRIGGER:-PT15M", false, Reminder::minutes_before(15)),
            ("TRIGGER:PT0S", false, Reminder::minutes_before(0)),
            (
                "TRIGGER:-PT120M",
                false,
                Reminder::Before {
                    amount: 2,
                    unit: Unit::Hours,
                },
            ),
            (
                "TRIGGER:-P1D",
                false,
                Reminder::Before {
                    amount: 1,
                    unit: Unit::Days,
                },
            ),
            (
                "TRIGGER:-P2W",
                false,
                Reminder::Before {
                    amount: 2,
                    unit: Unit::Weeks,
                },
            ),
            (
                "TRIGGER:PT9H",
                true,
                Reminder::DayAt {
                    days: 0,
                    minutes: 540,
                },
            ),
            (
                "TRIGGER:-PT15H",
                true,
                Reminder::DayAt {
                    days: 1,
                    minutes: 540,
                },
            ),
            (
                "TRIGGER:-P1W",
                true,
                Reminder::DayAt {
                    days: 7,
                    minutes: 0,
                },
            ),
        ];
        for (trigger, all_day, want) in cases {
            let a = alarm(trigger);
            let r = Reminder::from_alarm(&a, all_day, Related::Start);
            assert_eq!(r, want, "{trigger}");
            // Unchanged, the alarm comes back as it was.
            assert_eq!(r.to_alarm(Some(&a), all_day, Related::Start), a);
            // A new one with the same trigger reads the same.
            assert_eq!(
                Reminder::from_alarm(
                    &r.to_alarm(None, all_day, Related::Start),
                    all_day,
                    Related::Start
                ),
                want,
                "{trigger}"
            );
        }
        for (trigger, all_day) in [
            ("TRIGGER:PT5M", false),
            ("TRIGGER;RELATED=END:-PT5M", false),
            ("TRIGGER;VALUE=DATE-TIME:20260101T080000Z", false),
            ("TRIGGER:P1DT1H", true),
            ("TRIGGER:-PT90S", false),
        ] {
            assert!(
                matches!(
                    Reminder::from_alarm(&alarm(trigger), all_day, Related::Start),
                    Reminder::Kept(_)
                ),
                "{trigger}"
            );
        }
        // A changed reminder keeps the rest of the alarm.
        let a = alarm("TRIGGER:-PT15M");
        let changed = Reminder::minutes_before(30).to_alarm(Some(&a), false, Related::Start);
        assert_eq!(changed.component().text("X-OTHER").as_deref(), Some("keep"));
        assert_eq!(
            Reminder::from_alarm(&changed, false, Related::Start),
            Reminder::minutes_before(30)
        );
    }

    /// A task's reminders count from when it is due.
    #[test]
    fn task_reminders_count_from_the_due_time() {
        let a = alarm("TRIGGER;RELATED=END:-PT15M");
        assert_eq!(
            Reminder::from_alarm(&a, false, Related::End),
            Reminder::minutes_before(15)
        );
        assert!(matches!(
            Reminder::from_alarm(&a, false, Related::Start),
            Reminder::Kept(_)
        ));
        let made = Reminder::DayAt {
            days: 1,
            minutes: 540,
        }
        .to_alarm(None, true, Related::End);
        assert_eq!(
            made.trigger(),
            Some(Trigger::Relative {
                offset: IcalDuration::parse("-PT15H").unwrap(),
                related: Related::End
            })
        );
        assert_eq!(
            Reminder::minutes_before(0).describe(true, Tz::UTC, Related::End),
            "When it is due"
        );
    }

    #[test]
    fn words() {
        let tz = Tz::UTC;
        assert_eq!(
            Reminder::minutes_before(1).describe(true, tz, Related::Start),
            "1 minute before"
        );
        assert_eq!(
            Reminder::minutes_before(0).describe(true, tz, Related::Start),
            "At the start"
        );
        assert_eq!(
            Reminder::DayAt {
                days: 1,
                minutes: 540
            }
            .describe(false, tz, Related::Start),
            "The day before at 9:00 am"
        );
        assert_eq!(
            Reminder::DayAt {
                days: 14,
                minutes: 0
            }
            .describe(true, tz, Related::Start),
            "2 weeks before at 00:00"
        );
        assert_eq!(
            describe_alarm(&alarm("TRIGGER;RELATED=END:PT1H30M"), true, tz),
            "1 hour 30 minutes after the end or due time"
        );
        assert_eq!(
            describe_alarm(&alarm("TRIGGER;VALUE=DATE-TIME:20261212T080000Z"), true, tz),
            "At Sat 12 Dec 2026 08:00"
        );
    }

    #[test]
    fn settings_read_back() {
        for s in ["none", "0m", "10m", "1h", "2d", "1w"] {
            assert_eq!(setting(parse_timed(s).unwrap().as_ref()), s);
        }
        for s in ["none", "09:00", "1d 18:30", "2w 08:00"] {
            assert_eq!(setting(parse_all_day(s).unwrap().as_ref()), s);
        }
        assert_eq!(
            parse_all_day("7d 9am").unwrap(),
            Some(Reminder::DayAt {
                days: 7,
                minutes: 540
            })
        );
        assert!(parse_timed("15").is_err() && parse_timed("xm").is_err());
        assert!(parse_all_day("1x 09:00").is_err() && parse_all_day("25:00").is_err());
    }

    #[test]
    fn switching_all_day() {
        let r = Reminder::minutes_before(15).for_all_day(true);
        assert_eq!(
            r,
            Reminder::DayAt {
                days: 0,
                minutes: 540
            }
        );
        assert_eq!(
            Reminder::Before {
                amount: 2,
                unit: Unit::Days
            }
            .for_all_day(true),
            Reminder::DayAt {
                days: 2,
                minutes: 540
            }
        );
        assert_eq!(
            Reminder::DayAt {
                days: 7,
                minutes: 540
            }
            .for_all_day(false),
            Reminder::Before {
                amount: 1,
                unit: Unit::Weeks
            }
        );
    }
}
