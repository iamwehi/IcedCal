//! The repeat rules the editor offers, how they map to RFC 5545 RRULEs, and how they
//! are written in words. Expansion itself is done by `icedcal-core`.

use chrono::{Datelike, NaiveDate, NaiveTime};
use chrono_tz::Tz;
use icedcal_core::ical::localize;
use icedcal_core::{IcalTime, RecurRule};

use crate::dates::{MONTHS, WD_LONG, WD_SHORT, days_in_month, fmt_date, wd};

const RRULE_DAYS: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
const ORD: [&str; 5] = ["first", "second", "third", "fourth", "last"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

impl Freq {
    pub const ALL: [Freq; 4] = [Freq::Daily, Freq::Weekly, Freq::Monthly, Freq::Yearly];

    fn rrule(self) -> &'static str {
        match self {
            Freq::Daily => "DAILY",
            Freq::Weekly => "WEEKLY",
            Freq::Monthly => "MONTHLY",
            Freq::Yearly => "YEARLY",
        }
    }

    /// The unit as the custom editor writes it after "Every n".
    pub fn unit(self, plural: bool) -> &'static str {
        match (self, plural) {
            (Freq::Daily, false) => "day",
            (Freq::Daily, true) => "days",
            (Freq::Weekly, false) => "week",
            (Freq::Weekly, true) => "weeks",
            (Freq::Monthly, false) => "month",
            (Freq::Monthly, true) => "months",
            (Freq::Yearly, false) => "year",
            (Freq::Yearly, true) => "years",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MonthMode {
    /// On the same day of the month as the start.
    Date,
    /// On the same weekday position as the start ("the second Saturday").
    Weekday,
}

/// A repeat rule as the editor shows it. At most one of `count` and `until`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub freq: Freq,
    pub interval: u32,
    /// Weekly only: weekday indices, 0 = Monday, sorted.
    pub by_day: Vec<usize>,
    pub month_mode: MonthMode,
    pub count: Option<u32>,
    /// The last day on which an occurrence may start (inclusive).
    pub until: Option<NaiveDate>,
}

impl Rule {
    pub fn new(freq: Freq) -> Self {
        Self {
            freq,
            interval: 1,
            by_day: Vec::new(),
            month_mode: MonthMode::Date,
            count: None,
            until: None,
        }
    }

    pub fn weekly(days: Vec<usize>) -> Self {
        Self {
            by_day: days,
            ..Self::new(Freq::Weekly)
        }
    }

    pub fn monthly(mode: MonthMode) -> Self {
        Self {
            month_mode: mode,
            ..Self::new(Freq::Monthly)
        }
    }

    /// The weekdays of a weekly rule, defaulting to the start's weekday.
    pub fn days(&self, start: NaiveDate) -> Vec<usize> {
        let mut d = if self.by_day.is_empty() {
            vec![wd(start)]
        } else {
            self.by_day.clone()
        };
        d.sort_unstable();
        d.dedup();
        d
    }

    /// Whether two rules repeat the same way, ignoring how they end.
    fn same_shape(&self, other: &Rule, start: NaiveDate) -> bool {
        self.freq == other.freq
            && self.interval.max(1) == other.interval.max(1)
            && (self.freq != Freq::Weekly || self.days(start) == other.days(start))
            && (self.freq != Freq::Monthly || self.month_mode == other.month_mode)
    }

    /// The rule as an RRULE for a series whose first occurrence is `dtstart`.
    pub fn to_rrule(&self, dtstart: &IcalTime, tz: Tz) -> RecurRule {
        let start = dtstart.date();
        let mut r = RecurRule::new(self.freq.rrule());
        if self.interval > 1 {
            r.set("INTERVAL", self.interval.to_string());
        }
        match self.freq {
            Freq::Weekly => {
                let days: Vec<&str> = self.days(start).iter().map(|&d| RRULE_DAYS[d]).collect();
                r.set("BYDAY", days.join(","));
            }
            Freq::Monthly => match self.month_mode {
                MonthMode::Date => r.set("BYMONTHDAY", start.day().to_string()),
                MonthMode::Weekday => {
                    let pos = position_in_month(start);
                    let n = if pos >= 5 { -1 } else { pos as i32 };
                    r.set("BYDAY", format!("{n}{}", RRULE_DAYS[wd(start)]));
                }
            },
            Freq::Daily | Freq::Yearly => {}
        }
        if let Some(c) = self.count {
            r.set("COUNT", c.max(1).to_string());
        } else if let Some(u) = self.until {
            let last = u.and_time(NaiveTime::from_hms_opt(23, 59, 59).unwrap());
            let instant = match dtstart {
                IcalTime::Zoned { .. } | IcalTime::Utc(_) => {
                    localize(dtstart.timezone().unwrap_or(tz), last)
                }
                _ => localize(tz, last),
            };
            r.set_until(instant, dtstart, tz);
        }
        r
    }

    /// Read an RRULE back into the editor's terms. `None` if it uses parts the editor
    /// cannot show (BYMONTH, BYSETPOS, several month days, …); such rules are kept as
    /// they are unless the person replaces them.
    pub fn from_rrule(r: &RecurRule, start: NaiveDate, tz: Tz) -> Option<Rule> {
        let text = r.to_string();
        let mut freq = None;
        let mut rule = Rule::new(Freq::Daily);
        let mut by_day: Option<&str> = None;
        let mut by_month_day: Option<&str> = None;
        let mut by_month: Option<&str> = None;
        for part in text.split(';') {
            let (k, v) = part.split_once('=')?;
            match k {
                "FREQ" => {
                    freq = Some(match v {
                        "DAILY" => Freq::Daily,
                        "WEEKLY" => Freq::Weekly,
                        "MONTHLY" => Freq::Monthly,
                        "YEARLY" => Freq::Yearly,
                        _ => return None,
                    })
                }
                "INTERVAL" => rule.interval = v.parse().ok().filter(|n| *n >= 1)?,
                "COUNT" => rule.count = Some(v.parse().ok()?),
                "UNTIL" => {}
                "WKST" if v == "MO" => {}
                "BYDAY" => by_day = Some(v),
                "BYMONTHDAY" => by_month_day = Some(v),
                "BYMONTH" => by_month = Some(v),
                _ => return None,
            }
        }
        rule.freq = freq?;
        rule.until = r.until().map(|u| match u {
            IcalTime::Utc(t) => t.with_timezone(&tz).date_naive(),
            other => other.date(),
        });
        let weekday = |s: &str| RRULE_DAYS.iter().position(|d| *d == s);
        match rule.freq {
            Freq::Daily => {
                if by_day.or(by_month_day).or(by_month).is_some() {
                    return None;
                }
            }
            Freq::Weekly => {
                if by_month_day.or(by_month).is_some() {
                    return None;
                }
                if let Some(days) = by_day {
                    rule.by_day = days.split(',').map(weekday).collect::<Option<Vec<_>>>()?;
                    rule.by_day.sort_unstable();
                    rule.by_day.dedup();
                }
            }
            Freq::Monthly => {
                if by_month.is_some() {
                    return None;
                }
                match (by_day, by_month_day) {
                    (None, None) => rule.month_mode = MonthMode::Date,
                    (None, Some(md)) if md.parse::<u32>().ok() == Some(start.day()) => {
                        rule.month_mode = MonthMode::Date
                    }
                    (Some(bd), None) => {
                        let split = bd.find(|c: char| c.is_ascii_alphabetic())?;
                        let (n, day) = bd.split_at(split);
                        let n: i32 = n.trim_start_matches('+').parse().ok()?;
                        let pos = position_in_month(start) as i32;
                        let is_last = start.day() + 7 > days_in_month(start);
                        let fits = n == pos || (n == -1 && is_last) || (n == 5 && pos == 5);
                        if weekday(day)? != wd(start) || !fits {
                            return None;
                        }
                        rule.month_mode = MonthMode::Weekday;
                    }
                    _ => return None,
                }
            }
            Freq::Yearly => {
                let month_ok =
                    by_month.is_none_or(|m| m.parse::<u32>().ok() == Some(start.month()));
                let day_ok =
                    by_month_day.is_none_or(|d| d.parse::<u32>().ok() == Some(start.day()));
                if by_day.is_some() || !month_ok || !day_ok {
                    return None;
                }
            }
        }
        Some(rule)
    }

    /// "Every 2 weeks on Tue, Thu, until Wed 30 Jun 2027".
    pub fn describe(&self, start: NaiveDate) -> String {
        let iv = self.interval.max(1);
        let every = |unit: &str| {
            if iv == 1 {
                format!("Every {unit}")
            } else {
                format!("Every {iv} {unit}s")
            }
        };
        let mut s = match self.freq {
            Freq::Daily => every("day"),
            Freq::Weekly => {
                let days = self.days(start);
                if iv == 1 && days == [0, 1, 2, 3, 4] {
                    "Every weekday".to_string()
                } else if days.len() == 1 {
                    format!("{} on {}", every("week"), WD_LONG[days[0]])
                } else {
                    let names: Vec<&str> = days.iter().map(|&d| WD_SHORT[d]).collect();
                    format!("{} on {}", every("week"), names.join(", "))
                }
            }
            Freq::Monthly => match self.month_mode {
                MonthMode::Weekday => format!(
                    "{} on the {} {}",
                    every("month"),
                    ORD[position_in_month(start) - 1],
                    WD_LONG[wd(start)]
                ),
                MonthMode::Date => format!("{} on day {}", every("month"), start.day()),
            },
            Freq::Yearly => format!(
                "{} on {} {}",
                every("year"),
                start.day(),
                MONTHS[start.month0() as usize]
            ),
        };
        if let Some(c) = self.count {
            s += &format!(", {c} times");
        } else if let Some(u) = self.until {
            s += &format!(", until {}", fmt_date(u));
        }
        s
    }
}

/// 1 to 5: which occurrence of its weekday `d` is within its month (5 means last).
pub fn position_in_month(d: NaiveDate) -> usize {
    (d.day() as usize).div_ceil(7)
}

/// The entries of the Repeat menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    None,
    Daily,
    Weekdays,
    Weekly,
    MonthlyDate,
    MonthlyWeekday,
    Yearly,
    Custom,
}

impl Preset {
    pub const ALL: [Preset; 8] = [
        Preset::None,
        Preset::Daily,
        Preset::Weekdays,
        Preset::Weekly,
        Preset::MonthlyDate,
        Preset::MonthlyWeekday,
        Preset::Yearly,
        Preset::Custom,
    ];

    pub fn label(self, start: NaiveDate) -> String {
        match self {
            Preset::None => "Does not repeat".into(),
            Preset::Daily => "Every day".into(),
            Preset::Weekdays => "Every weekday".into(),
            Preset::Weekly => format!("Every week on {}", WD_LONG[wd(start)]),
            Preset::MonthlyDate => format!("Every month on day {}", start.day()),
            Preset::MonthlyWeekday => format!(
                "Every month on the {} {}",
                ORD[position_in_month(start) - 1],
                WD_LONG[wd(start)]
            ),
            Preset::Yearly => format!(
                "Every year on {} {}",
                start.day(),
                MONTHS[start.month0() as usize]
            ),
            Preset::Custom => "Custom…".into(),
        }
    }

    /// The rule a preset stands for; `None` for "Does not repeat" and "Custom".
    pub fn rule(self, start: NaiveDate) -> Option<Rule> {
        match self {
            Preset::None | Preset::Custom => None,
            Preset::Daily => Some(Rule::new(Freq::Daily)),
            Preset::Weekdays => Some(Rule::weekly(vec![0, 1, 2, 3, 4])),
            Preset::Weekly => Some(Rule::weekly(vec![wd(start)])),
            Preset::MonthlyDate => Some(Rule::monthly(MonthMode::Date)),
            Preset::MonthlyWeekday => Some(Rule::monthly(MonthMode::Weekday)),
            Preset::Yearly => Some(Rule::new(Freq::Yearly)),
        }
    }

    /// Which preset a rule is, or `Custom`. A rule with an end is always custom.
    pub fn of(rule: Option<&Rule>, start: NaiveDate) -> Preset {
        let Some(rule) = rule else {
            return Preset::None;
        };
        if rule.count.is_some() || rule.until.is_some() {
            return Preset::Custom;
        }
        Preset::ALL
            .into_iter()
            .find(|p| p.rule(start).is_some_and(|r| r.same_shape(rule, start)))
            .unwrap_or(Preset::Custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn words() {
        let start = d("2026-12-08"); // a Tuesday, the second in its month
        assert_eq!(
            Rule::weekly(vec![0, 1, 2, 3, 4]).describe(start),
            "Every weekday"
        );
        let mut r = Rule::weekly(vec![3, 1]);
        r.interval = 2;
        assert_eq!(r.describe(start), "Every 2 weeks on Tue, Thu");
        assert_eq!(
            Rule::weekly(vec![]).describe(start),
            "Every week on Tuesday"
        );
        let mut m = Rule::monthly(MonthMode::Weekday);
        m.until = Some(d("2027-04-07"));
        assert_eq!(
            m.describe(start),
            "Every month on the second Tuesday, until Wed 7 Apr 2027"
        );
        let mut y = Rule::new(Freq::Yearly);
        y.count = Some(10);
        assert_eq!(
            y.describe(d("2026-12-12")),
            "Every year on 12 December, 10 times"
        );
    }

    #[test]
    fn rrule_round_trip() {
        let tz = chrono_tz::Europe::Berlin;
        let start = d("2027-01-29"); // the fifth Friday, which means last
        let dtstart = IcalTime::zoned(start.and_hms_opt(10, 0, 0).unwrap(), tz);
        let mut m = Rule::monthly(MonthMode::Weekday);
        m.until = Some(d("2027-06-30"));
        let rr = m.to_rrule(&dtstart, tz);
        assert_eq!(rr.get("BYDAY"), Some("-1FR"));
        assert_eq!(Rule::from_rrule(&rr, start, tz), Some(m));

        let mut w = Rule::weekly(vec![1, 3]);
        w.interval = 2;
        w.count = Some(6);
        let rr = w.to_rrule(&dtstart, tz);
        assert_eq!(rr.to_string(), "FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,TH;COUNT=6");
        assert_eq!(Rule::from_rrule(&rr, start, tz), Some(w));

        let odd = RecurRule::parse("FREQ=MONTHLY;BYSETPOS=-1;BYDAY=MO,TU,WE,TH,FR");
        assert_eq!(Rule::from_rrule(&odd, start, tz), None);
    }

    #[test]
    fn presets() {
        let start = d("2026-12-12");
        assert_eq!(Preset::of(None, start), Preset::None);
        assert_eq!(
            Preset::of(Some(&Rule::weekly(vec![5])), start),
            Preset::Weekly
        );
        assert_eq!(
            Preset::of(Some(&Rule::weekly(vec![])), start),
            Preset::Weekly
        );
        assert_eq!(
            Preset::of(Some(&Rule::weekly(vec![0, 1])), start),
            Preset::Custom
        );
        assert_eq!(
            Preset::MonthlyWeekday.label(start),
            "Every month on the second Saturday"
        );
    }
}
