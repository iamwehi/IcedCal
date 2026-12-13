//! Typed iCalendar values: DATE / DATE-TIME, DURATION and RRULE.

use std::fmt;

use chrono::{
    DateTime, Days, Duration, LocalResult, NaiveDate, NaiveDateTime, NaiveTime, Offset, TimeZone,
    Timelike, Utc,
};
use chrono_tz::Tz;

use super::component::Property;
use super::tz::resolve_tzid;

/// A DATE or DATE-TIME value in any of the forms RFC 5545 allows.
///
/// `Date` values are all-day. `Floating` times have no zone and mean "this wall-clock
/// time wherever the user is". `Zoned` keeps the original TZID text so it can be written
/// back unchanged, even when we cannot resolve it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum IcalTime {
    Date(NaiveDate),
    Floating(NaiveDateTime),
    Utc(DateTime<Utc>),
    Zoned { local: NaiveDateTime, tzid: String },
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid date/time value {0:?}")]
pub struct InvalidTime(pub String);

impl IcalTime {
    /// A zoned time from a chrono-tz zone.
    pub fn zoned(local: NaiveDateTime, tz: Tz) -> Self {
        IcalTime::Zoned {
            local,
            tzid: tz.name().to_string(),
        }
    }

    /// Read a DTSTART/DTEND/DUE/RECURRENCE-ID/EXDATE-like property (first value only).
    pub fn from_property(prop: &Property) -> Result<Self, InvalidTime> {
        let first = prop.value.split(',').next().unwrap_or("");
        Self::parse_with(first, prop.param("VALUE"), prop.param("TZID"))
    }

    /// Read every comma-separated value of a property (EXDATE, RDATE).
    /// PERIOD values contribute their start.
    pub fn list_from_property(prop: &Property) -> Vec<Self> {
        prop.value
            .split(',')
            .filter(|s| !s.trim().is_empty())
            .filter_map(|v| {
                let v = v.split('/').next().unwrap_or(v);
                let value_type = prop
                    .param("VALUE")
                    .filter(|t| !t.eq_ignore_ascii_case("PERIOD"));
                Self::parse_with(v, value_type, prop.param("TZID")).ok()
            })
            .collect()
    }

    pub fn parse_with(
        value: &str,
        value_type: Option<&str>,
        tzid: Option<&str>,
    ) -> Result<Self, InvalidTime> {
        let v = value.trim();
        let is_date = value_type.is_some_and(|t| t.eq_ignore_ascii_case("DATE"))
            || (v.len() == 8 && !v.contains('T'));
        if is_date {
            let d = NaiveDate::parse_from_str(&v[..8.min(v.len())], "%Y%m%d")
                .map_err(|_| InvalidTime(v.into()))?;
            return Ok(IcalTime::Date(d));
        }
        let (body, utc) = match v.strip_suffix(['Z', 'z']) {
            Some(b) => (b, true),
            None => (v, false),
        };
        let naive = NaiveDateTime::parse_from_str(body, "%Y%m%dT%H%M%S")
            .or_else(|_| NaiveDateTime::parse_from_str(body, "%Y%m%dT%H%M"))
            .map_err(|_| InvalidTime(v.into()))?;
        Ok(if utc {
            IcalTime::Utc(Utc.from_utc_datetime(&naive))
        } else if let Some(tzid) = tzid {
            IcalTime::Zoned {
                local: naive,
                tzid: tzid.to_string(),
            }
        } else {
            IcalTime::Floating(naive)
        })
    }

    /// Format as a property named `name` with the right VALUE/TZID parameters.
    pub fn to_property(&self, name: &str) -> Property {
        let p = Property::new(name, self.value_string());
        match self {
            IcalTime::Date(_) => p.with_param("VALUE", "DATE"),
            IcalTime::Zoned { tzid, .. } => p.with_param("TZID", tzid.clone()),
            _ => p,
        }
    }

    /// The value text without parameters, e.g. `20260105T090000Z`.
    pub fn value_string(&self) -> String {
        match self {
            IcalTime::Date(d) => d.format("%Y%m%d").to_string(),
            IcalTime::Floating(n) | IcalTime::Zoned { local: n, .. } => {
                n.format("%Y%m%dT%H%M%S").to_string()
            }
            IcalTime::Utc(u) => u.format("%Y%m%dT%H%M%SZ").to_string(),
        }
    }

    pub fn is_date(&self) -> bool {
        matches!(self, IcalTime::Date(_))
    }

    /// The wall-clock time in the value's own frame (UTC for `Utc`, midnight for dates).
    pub fn naive_local(&self) -> NaiveDateTime {
        match self {
            IcalTime::Date(d) => d.and_time(NaiveTime::MIN),
            IcalTime::Floating(n) | IcalTime::Zoned { local: n, .. } => *n,
            IcalTime::Utc(u) => u.naive_utc(),
        }
    }

    pub fn date(&self) -> NaiveDate {
        self.naive_local().date()
    }

    /// The zone this value lives in, if it has one we can resolve.
    pub fn timezone(&self) -> Option<Tz> {
        match self {
            IcalTime::Zoned { tzid, .. } => resolve_tzid(tzid),
            IcalTime::Utc(_) => Some(Tz::UTC),
            _ => None,
        }
    }

    /// The absolute instant. Dates and floating times are read in `local_tz` (the zone
    /// the user is viewing in); unknown TZIDs fall back to `local_tz` too.
    pub fn to_utc(&self, local_tz: Tz) -> DateTime<Utc> {
        match self {
            IcalTime::Utc(u) => *u,
            IcalTime::Zoned { local, tzid } => {
                localize(resolve_tzid(tzid).unwrap_or(local_tz), *local)
            }
            other => localize(local_tz, other.naive_local()),
        }
    }

    /// A stable key to compare RECURRENCE-IDs with instances regardless of how each
    /// was written (UTC vs. TZID). Floating values and dates are keyed as if UTC.
    pub fn recurrence_key(&self) -> i64 {
        self.to_utc(Tz::UTC).timestamp()
    }

    /// Rebuild a value of the same form (same TZID, DATE-ness, UTC-ness) as `self`
    /// from a wall-clock time in that frame.
    pub fn with_naive_local(&self, local: NaiveDateTime) -> IcalTime {
        match self {
            IcalTime::Date(_) => IcalTime::Date(local.date()),
            IcalTime::Floating(_) => IcalTime::Floating(local),
            IcalTime::Utc(_) => IcalTime::Utc(Utc.from_utc_datetime(&local)),
            IcalTime::Zoned { tzid, .. } => IcalTime::Zoned {
                local,
                tzid: tzid.clone(),
            },
        }
    }

    /// Express an instant in the same form as `self` (used for EXDATE / RECURRENCE-ID,
    /// which should match DTSTART's form).
    pub fn same_form_at(&self, instant: DateTime<Utc>, local_tz: Tz) -> IcalTime {
        match self {
            IcalTime::Date(_) => IcalTime::Date(instant.with_timezone(&local_tz).date_naive()),
            IcalTime::Floating(_) => {
                IcalTime::Floating(instant.with_timezone(&local_tz).naive_local())
            }
            IcalTime::Utc(_) => IcalTime::Utc(instant),
            IcalTime::Zoned { tzid, .. } => {
                let tz = resolve_tzid(tzid).unwrap_or(local_tz);
                IcalTime::Zoned {
                    local: instant.with_timezone(&tz).naive_local(),
                    tzid: tzid.clone(),
                }
            }
        }
    }

    /// Add a duration: the day part is nominal (wall clock), the time part exact.
    pub fn add(&self, d: &IcalDuration) -> IcalTime {
        let sign = if d.negative { -1 } else { 1 };
        let days = sign * (d.weeks as i64 * 7 + d.days as i64);
        let secs = sign * d.time_seconds();
        match self {
            IcalTime::Date(date) => {
                // Dates only move by whole days; a time part rounds towards it.
                let total = days + secs.div_euclid(86_400);
                IcalTime::Date(add_days(*date, total))
            }
            IcalTime::Floating(n) => {
                IcalTime::Floating(add_days_dt(*n, days) + Duration::seconds(secs))
            }
            IcalTime::Utc(u) => IcalTime::Utc(
                Utc.from_utc_datetime(&add_days_dt(u.naive_utc(), days)) + Duration::seconds(secs),
            ),
            IcalTime::Zoned { local, tzid } => {
                let shifted = add_days_dt(*local, days);
                let local = match resolve_tzid(tzid) {
                    Some(tz) if secs != 0 => (localize(tz, shifted) + Duration::seconds(secs))
                        .with_timezone(&tz)
                        .naive_local(),
                    _ => shifted + Duration::seconds(secs),
                };
                IcalTime::Zoned {
                    local,
                    tzid: tzid.clone(),
                }
            }
        }
    }

    /// The duration from `self` to `later`, as days (wall clock) plus seconds, which
    /// is what [`IcalTime::add`] expects. Both should be the same form.
    pub fn duration_until(&self, later: &IcalTime) -> IcalDuration {
        let same_frame = self.same_frame(later);
        let (a, b) = if same_frame {
            (self.naive_local(), later.naive_local())
        } else {
            (
                self.to_utc(Tz::UTC).naive_utc(),
                later.to_utc(Tz::UTC).naive_utc(),
            )
        };
        IcalDuration::from_wall_clock(a, b)
    }

    /// Whether both values are wall-clock times in the same frame: both dates, both
    /// floating, both UTC, or both in the same TZID.
    pub fn same_frame(&self, other: &IcalTime) -> bool {
        match (self, other) {
            (IcalTime::Date(_), IcalTime::Date(_))
            | (IcalTime::Floating(_), IcalTime::Floating(_))
            | (IcalTime::Utc(_), IcalTime::Utc(_)) => true,
            (IcalTime::Zoned { tzid: a, .. }, IcalTime::Zoned { tzid: b, .. }) => a == b,
            _ => false,
        }
    }

    /// Replace the calendar date, keeping the time of day and form.
    pub fn with_date(&self, date: NaiveDate) -> IcalTime {
        self.with_naive_local(date.and_time(self.naive_local().time()))
    }
}

impl fmt::Display for IcalTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IcalTime::Zoned { tzid, .. } => write!(f, "{} ({tzid})", self.value_string()),
            _ => f.write_str(&self.value_string()),
        }
    }
}

/// Resolve a wall-clock time in `tz`. Ambiguous times (DST fall-back) take the first
/// occurrence; times in a gap (spring-forward) are moved forward past the gap, as
/// RFC 5545 §3.3.5 specifies.
pub fn localize(tz: Tz, local: NaiveDateTime) -> DateTime<Utc> {
    match tz.from_local_datetime(&local) {
        LocalResult::Single(t) => t.with_timezone(&Utc),
        LocalResult::Ambiguous(a, _) => a.with_timezone(&Utc),
        LocalResult::None => {
            // Use the offset in force just before the gap.
            let before = tz
                .offset_from_utc_datetime(&(local - Duration::hours(3)))
                .fix();
            (local - Duration::seconds(before.local_minus_utc() as i64)).and_utc()
        }
    }
}

fn add_days(d: NaiveDate, days: i64) -> NaiveDate {
    if days >= 0 {
        d.checked_add_days(Days::new(days as u64)).unwrap_or(d)
    } else {
        d.checked_sub_days(Days::new(days.unsigned_abs()))
            .unwrap_or(d)
    }
}

fn add_days_dt(n: NaiveDateTime, days: i64) -> NaiveDateTime {
    add_days(n.date(), days).and_time(n.time())
}

/// An RFC 5545 DURATION (`P1W`, `-PT15M`, `P1DT2H`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct IcalDuration {
    pub negative: bool,
    pub weeks: u32,
    pub days: u32,
    pub hours: u32,
    pub minutes: u32,
    pub seconds: u32,
}

impl IcalDuration {
    pub fn days(days: u32) -> Self {
        Self {
            days,
            ..Default::default()
        }
    }

    pub fn seconds(total: i64) -> Self {
        let negative = total < 0;
        let t = total.unsigned_abs();
        Self {
            negative,
            hours: (t / 3600) as u32,
            minutes: ((t % 3600) / 60) as u32,
            seconds: (t % 60) as u32,
            ..Default::default()
        }
    }

    /// Days + remaining seconds between two wall-clock times.
    pub fn from_wall_clock(a: NaiveDateTime, b: NaiveDateTime) -> Self {
        let negative = b < a;
        let (a, b) = if negative { (b, a) } else { (a, b) };
        let mut days = (b.date() - a.date()).num_days();
        let mut secs = b.time().num_seconds_from_midnight() as i64
            - a.time().num_seconds_from_midnight() as i64;
        if secs < 0 {
            days -= 1;
            secs += 86_400;
        }
        let mut d = Self::seconds(secs);
        d.days = days as u32;
        d.negative = negative && (days != 0 || secs != 0);
        d
    }

    pub fn time_seconds(&self) -> i64 {
        self.hours as i64 * 3600 + self.minutes as i64 * 60 + self.seconds as i64
    }

    /// Approximate length (days counted as 24h). Good for sorting and range padding.
    pub fn approx(&self) -> Duration {
        let s = (self.weeks as i64 * 7 + self.days as i64) * 86_400 + self.time_seconds();
        Duration::seconds(if self.negative { -s } else { s })
    }

    pub fn is_zero(&self) -> bool {
        self.approx().is_zero()
    }

    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        let (negative, s) = match s.as_bytes().first()? {
            b'-' => (true, &s[1..]),
            b'+' => (false, &s[1..]),
            _ => (false, s),
        };
        let s = s.strip_prefix(['P', 'p'])?;
        let mut d = IcalDuration {
            negative,
            ..Default::default()
        };
        let mut in_time = false;
        let mut num = String::new();
        let mut any = false;
        for c in s.chars() {
            match c.to_ascii_uppercase() {
                'T' => in_time = true,
                c if c.is_ascii_digit() => num.push(c),
                unit => {
                    let n: u32 = num.parse().ok()?;
                    num.clear();
                    any = true;
                    match (unit, in_time) {
                        ('W', false) => d.weeks = n,
                        ('D', false) => d.days = n,
                        ('H', true) => d.hours = n,
                        ('M', true) => d.minutes = n,
                        ('S', true) => d.seconds = n,
                        _ => return None,
                    }
                }
            }
        }
        (any && num.is_empty()).then_some(d)
    }
}

impl fmt::Display for IcalDuration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.negative {
            f.write_str("-")?;
        }
        f.write_str("P")?;
        if self.weeks > 0 {
            write!(f, "{}W", self.weeks)?;
        }
        if self.days > 0 {
            write!(f, "{}D", self.days)?;
        }
        if self.time_seconds() > 0 {
            f.write_str("T")?;
            if self.hours > 0 {
                write!(f, "{}H", self.hours)?;
            }
            if self.minutes > 0 {
                write!(f, "{}M", self.minutes)?;
            }
            if self.seconds > 0 {
                write!(f, "{}S", self.seconds)?;
            }
        } else if self.weeks == 0 && self.days == 0 {
            f.write_str("T0S")?;
        }
        Ok(())
    }
}

/// An RRULE value, kept as its ordered `KEY=VALUE` parts so that rules we do not
/// touch are written back exactly as they came.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecurRule {
    parts: Vec<(String, String)>,
}

impl RecurRule {
    pub fn parse(s: &str) -> Self {
        let s = s.trim();
        let s = s.strip_prefix("RRULE:").unwrap_or(s);
        let parts = s
            .split(';')
            .filter(|p| !p.is_empty())
            .map(|p| match p.split_once('=') {
                Some((k, v)) => (k.trim().to_ascii_uppercase(), v.trim().to_string()),
                None => (p.trim().to_ascii_uppercase(), String::new()),
            })
            .collect();
        Self { parts }
    }

    /// A rule with just `FREQ`, e.g. `RecurRule::new("WEEKLY")`.
    pub fn new(freq: &str) -> Self {
        Self {
            parts: vec![("FREQ".into(), freq.to_ascii_uppercase())],
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.parts
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.as_str())
    }

    pub fn set(&mut self, key: &str, value: impl Into<String>) {
        let value = value.into();
        match self
            .parts
            .iter_mut()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
        {
            Some((_, v)) => *v = value,
            None => self.parts.push((key.to_ascii_uppercase(), value)),
        }
    }

    pub fn with(mut self, key: &str, value: impl Into<String>) -> Self {
        self.set(key, value);
        self
    }

    pub fn remove(&mut self, key: &str) {
        self.parts.retain(|(k, _)| !k.eq_ignore_ascii_case(key));
    }

    pub fn freq(&self) -> Option<&str> {
        self.get("FREQ")
    }

    pub fn count(&self) -> Option<u32> {
        self.get("COUNT").and_then(|c| c.parse().ok())
    }

    /// UNTIL as written (a DATE, a UTC DATE-TIME or — non-conformant but common — floating).
    pub fn until(&self) -> Option<IcalTime> {
        self.get("UNTIL")
            .and_then(|u| IcalTime::parse_with(u, None, None).ok())
    }

    /// Set UNTIL in the form RFC 5545 requires for a rule whose DTSTART is `dtstart`:
    /// a DATE for all-day series, floating for floating series, otherwise UTC.
    pub fn set_until(&mut self, last: DateTime<Utc>, dtstart: &IcalTime, local_tz: Tz) {
        let value = match dtstart {
            IcalTime::Date(_) => last.with_timezone(&local_tz).format("%Y%m%d").to_string(),
            IcalTime::Floating(_) => last
                .with_timezone(&local_tz)
                .format("%Y%m%dT%H%M%S")
                .to_string(),
            _ => last.format("%Y%m%dT%H%M%SZ").to_string(),
        };
        self.remove("COUNT");
        self.set("UNTIL", value);
    }

    /// The rule without UNTIL (for handing to the expansion engine, which wants UNTIL
    /// as a typed value).
    pub(crate) fn without_until(&self) -> String {
        self.parts
            .iter()
            .filter(|(k, _)| k != "UNTIL")
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(";")
    }
}

impl fmt::Display for RecurRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, (k, v)) in self.parts.iter().enumerate() {
            if i > 0 {
                f.write_str(";")?;
            }
            write!(f, "{k}={v}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    #[test]
    fn parses_all_forms() {
        assert_eq!(
            IcalTime::parse_with("20260105", Some("DATE"), None).unwrap(),
            IcalTime::Date(NaiveDate::from_ymd_opt(2026, 1, 5).unwrap())
        );
        assert!(matches!(
            IcalTime::parse_with("20260105T090000Z", None, None).unwrap(),
            IcalTime::Utc(_)
        ));
        assert!(matches!(
            IcalTime::parse_with("20260105T090000", None, Some("Europe/Berlin")).unwrap(),
            IcalTime::Zoned { .. }
        ));
        assert!(matches!(
            IcalTime::parse_with("20260105T090000", None, None).unwrap(),
            IcalTime::Floating(_)
        ));
    }

    #[test]
    fn property_round_trip() {
        let t = IcalTime::Zoned {
            local: dt("2026-01-05 09:00"),
            tzid: "Europe/Berlin".into(),
        };
        let p = t.to_property("DTSTART");
        assert_eq!(p.param("TZID"), Some("Europe/Berlin"));
        assert_eq!(IcalTime::from_property(&p).unwrap(), t);
        let d = IcalTime::Date(NaiveDate::from_ymd_opt(2026, 1, 5).unwrap());
        assert_eq!(
            IcalTime::from_property(&d.to_property("DTSTART")).unwrap(),
            d
        );
    }

    #[test]
    fn zoned_to_utc_and_dst_gap() {
        let t = IcalTime::Zoned {
            local: dt("2026-07-01 12:00"),
            tzid: "Europe/Berlin".into(),
        };
        assert_eq!(t.to_utc(Tz::UTC).format("%H:%M").to_string(), "10:00");
        // 02:30 does not exist on 2026-03-29 in Berlin; it means 03:30 CEST = 01:30Z.
        let gap = localize(Tz::Europe__Berlin, dt("2026-03-29 02:30"));
        assert_eq!(gap.format("%H:%M").to_string(), "01:30");
    }

    #[test]
    fn add_is_wall_clock_for_days() {
        // One day after 09:00 the day before DST starts is still 09:00 local.
        let t = IcalTime::Zoned {
            local: dt("2026-03-28 09:00"),
            tzid: "Europe/Berlin".into(),
        };
        let next = t.add(&IcalDuration::days(1));
        assert_eq!(next.naive_local(), dt("2026-03-29 09:00"));
        // Exact hours across the jump: 01:00 + 2h = 04:00 local.
        let t = t.with_naive_local(dt("2026-03-29 01:00"));
        let later = t.add(&IcalDuration::seconds(7200));
        assert_eq!(later.naive_local(), dt("2026-03-29 04:00"));
    }

    #[test]
    fn durations() {
        let d = IcalDuration::parse("-PT15M").unwrap();
        assert!(d.negative && d.minutes == 15);
        assert_eq!(IcalDuration::parse("P1W").unwrap().to_string(), "P1W");
        assert_eq!(
            IcalDuration::parse("P1DT2H3M4S").unwrap().to_string(),
            "P1DT2H3M4S"
        );
        assert!(IcalDuration::parse("P").is_none());
        assert!(IcalDuration::parse("PT1D").is_none());
        let w = IcalDuration::from_wall_clock(dt("2026-01-01 22:00"), dt("2026-01-03 01:30"));
        assert_eq!((w.days, w.hours, w.minutes), (1, 3, 30));
    }

    #[test]
    fn recur_rule_keeps_order_and_edits() {
        let mut r = RecurRule::parse("FREQ=WEEKLY;BYDAY=MO,WE;COUNT=10;WKST=SU");
        assert_eq!(r.count(), Some(10));
        r.set_until(
            Utc.with_ymd_and_hms(2026, 2, 1, 8, 0, 0).unwrap(),
            &IcalTime::Utc(Utc::now()),
            Tz::UTC,
        );
        assert_eq!(
            r.to_string(),
            "FREQ=WEEKLY;BYDAY=MO,WE;WKST=SU;UNTIL=20260201T080000Z"
        );
        assert_eq!(r.without_until(), "FREQ=WEEKLY;BYDAY=MO,WE;WKST=SU");
    }
}
