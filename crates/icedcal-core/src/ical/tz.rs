//! TZID resolution and VTIMEZONE generation.

use chrono::{DateTime, Duration, NaiveDate, NaiveTime, Offset, TimeZone, Utc};
use chrono_tz::{OffsetComponents, Tz};

use super::component::{Component, Property};

/// Map a TZID as found in the wild to an IANA zone.
///
/// Handles plain IANA names, vendor-prefixed ids such as
/// `/mozilla.org/20050126_1/Europe/Berlin` or `/citadel.org/20190914_1/Europe/Berlin`,
/// and common Windows zone names that Outlook/Exchange emit.
pub fn resolve_tzid(tzid: &str) -> Option<Tz> {
    let t = tzid.trim().trim_matches('"');
    if let Ok(tz) = t.parse::<Tz>() {
        return Some(tz);
    }
    let parts: Vec<&str> = t.split('/').filter(|p| !p.is_empty()).collect();
    for i in 1..parts.len() {
        if let Ok(tz) = parts[i..].join("/").parse::<Tz>() {
            return Some(tz);
        }
    }
    windows_zone(t)
}

fn windows_zone(name: &str) -> Option<Tz> {
    const MAP: &[(&str, &str)] = &[
        ("UTC", "Etc/UTC"),
        ("GMT Standard Time", "Europe/London"),
        ("Greenwich Standard Time", "Atlantic/Reykjavik"),
        ("W. Europe Standard Time", "Europe/Berlin"),
        ("Central Europe Standard Time", "Europe/Budapest"),
        ("Romance Standard Time", "Europe/Paris"),
        ("Central European Standard Time", "Europe/Warsaw"),
        ("E. Europe Standard Time", "Europe/Chisinau"),
        ("FLE Standard Time", "Europe/Kiev"),
        ("GTB Standard Time", "Europe/Bucharest"),
        ("Russian Standard Time", "Europe/Moscow"),
        ("Turkey Standard Time", "Europe/Istanbul"),
        ("Israel Standard Time", "Asia/Jerusalem"),
        ("South Africa Standard Time", "Africa/Johannesburg"),
        ("Arabian Standard Time", "Asia/Dubai"),
        ("India Standard Time", "Asia/Kolkata"),
        ("China Standard Time", "Asia/Shanghai"),
        ("Singapore Standard Time", "Asia/Singapore"),
        ("Tokyo Standard Time", "Asia/Tokyo"),
        ("Korea Standard Time", "Asia/Seoul"),
        ("AUS Eastern Standard Time", "Australia/Sydney"),
        ("E. Australia Standard Time", "Australia/Brisbane"),
        ("New Zealand Standard Time", "Pacific/Auckland"),
        ("Eastern Standard Time", "America/New_York"),
        ("Central Standard Time", "America/Chicago"),
        ("Mountain Standard Time", "America/Denver"),
        ("US Mountain Standard Time", "America/Phoenix"),
        ("Pacific Standard Time", "America/Los_Angeles"),
        ("Alaskan Standard Time", "America/Anchorage"),
        ("Hawaiian Standard Time", "Pacific/Honolulu"),
        ("Atlantic Standard Time", "America/Halifax"),
        ("E. South America Standard Time", "America/Sao_Paulo"),
        ("Argentina Standard Time", "America/Buenos_Aires"),
        ("Canada Central Standard Time", "America/Regina"),
        ("Mexico Standard Time", "America/Mexico_City"),
        ("Central Standard Time (Mexico)", "America/Mexico_City"),
    ];
    MAP.iter()
        .find(|(w, _)| w.eq_ignore_ascii_case(name))
        .and_then(|(_, iana)| iana.parse().ok())
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Observance {
    offset: i32,
    dst: bool,
}

fn observance(tz: Tz, at: DateTime<Utc>) -> (Observance, String) {
    let off = tz.offset_from_utc_datetime(&at.naive_utc());
    (
        Observance {
            offset: off.fix().local_minus_utc(),
            dst: !off.dst_offset().is_zero(),
        },
        off.to_string(),
    )
}

/// Build a VTIMEZONE for `tz` that is exact for every instant between `from` and `to`.
///
/// chrono-tz does not expose its rules, so the transitions are found by scanning and
/// written as explicit DTSTART/RDATE onsets. Servers and clients that check TZIDs
/// (RFC 4791 §4.1 requires a VTIMEZONE for each one used) accept this form.
pub fn vtimezone(tz: Tz, from: NaiveDate, to: NaiveDate) -> Component {
    let mut vtz = Component::new("VTIMEZONE");
    vtz.add_property(Property::new("TZID", tz.name()));

    let start = from.and_time(NaiveTime::MIN).and_utc();
    let end = to.and_time(NaiveTime::MIN).and_utc();
    let (mut current, mut current_name) = observance(tz, start);

    // (onset instant, offset before, observance after, abbreviation after)
    let mut transitions: Vec<(DateTime<Utc>, i32, Observance, String)> = Vec::new();
    let mut t = start;
    while t < end {
        let next = t + Duration::days(1);
        let (obs, name) = observance(tz, next);
        if obs != current || name != current_name {
            // Binary search for the exact second of the change.
            let (mut lo, mut hi) = (t, next);
            while hi - lo > Duration::seconds(1) {
                let mid = lo + (hi - lo) / 2;
                if observance(tz, mid).0 == current && observance(tz, mid).1 == current_name {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            transitions.push((hi, current.offset, obs, name.clone()));
            current = obs;
            current_name = name;
        }
        t = next;
    }

    // The observance in force at `from`, so early dates in the range are covered too.
    let (first_obs, first_name) = observance(tz, start);
    let mut groups: Vec<(i32, Observance, String, Vec<DateTime<Utc>>)> =
        vec![(first_obs.offset, first_obs, first_name, vec![start])];
    for (at, before, obs, name) in transitions {
        match groups
            .iter_mut()
            .find(|(b, o, n, _)| *b == before && *o == obs && *n == name)
        {
            Some(g) => g.3.push(at),
            None => groups.push((before, obs, name, vec![at])),
        }
    }

    for (before, obs, name, onsets) in groups {
        let mut sub = Component::new(if obs.dst { "DAYLIGHT" } else { "STANDARD" });
        let local = |at: &DateTime<Utc>| {
            (at.naive_utc() + Duration::seconds(before as i64))
                .format("%Y%m%dT%H%M%S")
                .to_string()
        };
        sub.add_property(Property::new("DTSTART", local(&onsets[0])));
        if onsets.len() > 1 {
            let rdates: Vec<String> = onsets[1..].iter().map(local).collect();
            sub.add_property(Property::new("RDATE", rdates.join(",")));
        }
        sub.add_property(Property::new("TZOFFSETFROM", format_offset(before)));
        sub.add_property(Property::new("TZOFFSETTO", format_offset(obs.offset)));
        sub.add_property(Property::new("TZNAME", name));
        vtz.components.push(sub);
    }
    vtz
}

fn format_offset(secs: i32) -> String {
    let sign = if secs < 0 { '-' } else { '+' };
    let s = secs.unsigned_abs();
    let (h, m, sec) = (s / 3600, (s % 3600) / 60, s % 60);
    if sec == 0 {
        format!("{sign}{h:02}{m:02}")
    } else {
        format!("{sign}{h:02}{m:02}{sec:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_vendor_and_windows_ids() {
        assert_eq!(resolve_tzid("Europe/Berlin"), Some(Tz::Europe__Berlin));
        assert_eq!(
            resolve_tzid("/mozilla.org/20050126_1/Europe/Berlin"),
            Some(Tz::Europe__Berlin)
        );
        assert_eq!(
            resolve_tzid("W. Europe Standard Time"),
            Some(Tz::Europe__Berlin)
        );
        assert_eq!(resolve_tzid("Mars/Olympus_Mons"), None);
    }

    #[test]
    fn vtimezone_has_both_observances() {
        let d = |y, m| NaiveDate::from_ymd_opt(y, m, 1).unwrap();
        let vtz = vtimezone(Tz::Europe__Berlin, d(2026, 1), d(2028, 1));
        let ics = vtz.to_ics();
        assert!(ics.contains("BEGIN:DAYLIGHT"), "{ics}");
        assert!(ics.contains("DTSTART:20260329T020000"), "{ics}");
        assert!(ics.contains("RDATE:20270328T020000"), "{ics}");
        assert!(ics.contains("TZOFFSETTO:+0200"));
        assert!(ics.contains("DTSTART:20261025T030000"), "{ics}");
        assert!(ics.contains("TZNAME:CEST"));

        let utc = vtimezone(Tz::UTC, d(2026, 1), d(2027, 1));
        assert_eq!(utc.components.len(), 1);
        assert!(utc.to_ics().contains("TZOFFSETTO:+0000"));
    }
}
