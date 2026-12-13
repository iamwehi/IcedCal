//! Expanding recurring items into concrete occurrences.
//!
//! RRULE arithmetic is delegated to the `rrule` crate; DTSTART, RDATE, EXDATE and
//! overridden instances (RECURRENCE-ID) are combined here. All-day and floating
//! series are expanded on the wall clock (no zone), zoned series in their own zone so
//! that DST is handled the way RFC 5545 expects.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{DateTime, Duration, NaiveDateTime, NaiveTime, TimeZone, Utc};
use chrono_tz::Tz;

use crate::ical::IcalTime;
use crate::model::{CalendarObject, Item};

/// Upper bound on instances produced by a single expansion call.
const MAX_INSTANCES: u16 = u16::MAX;

/// One concrete occurrence of an event or todo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Occurrence {
    /// Index into [`CalendarObject::items`] of the item whose content (summary,
    /// location, …) applies to this occurrence: the master or an override.
    pub item_index: usize,
    /// Identifies the occurrence inside its series; `None` for non-recurring items.
    /// Pass it back to the edit functions.
    pub recurrence_id: Option<IcalTime>,
    /// Start (DTSTART). `None` only for todos that have a DUE but no DTSTART.
    pub start: Option<IcalTime>,
    /// End: DTEND for events (exclusive; the day after for all-day events), DUE for todos.
    pub end: Option<IcalTime>,
    /// This occurrence was individually modified.
    pub is_override: bool,
}

impl Occurrence {
    pub fn is_all_day(&self) -> bool {
        self.start
            .as_ref()
            .or(self.end.as_ref())
            .is_some_and(IcalTime::is_date)
    }

    /// Start and end as instants, reading all-day/floating values in `local_tz`.
    pub fn instants(&self, local_tz: Tz) -> (Option<DateTime<Utc>>, Option<DateTime<Utc>>) {
        (
            self.start.as_ref().map(|t| t.to_utc(local_tz)),
            self.end.as_ref().map(|t| t.to_utc(local_tz)),
        )
    }
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum RecurrenceError {
    #[error("invalid RRULE {rule:?}: {reason}")]
    InvalidRule { rule: String, reason: String },
}

impl CalendarObject {
    /// Every occurrence that overlaps `[from, to)`, sorted by start.
    ///
    /// `local_tz` is the zone the user views the calendar in; it decides where
    /// all-day and floating items fall. Items with neither start nor end (undated
    /// todos) have no occurrences.
    pub fn occurrences(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        local_tz: Tz,
    ) -> Result<Vec<Occurrence>, RecurrenceError> {
        let mut out = Vec::new();
        let master_idx = self.items.iter().position(|i| i.recurrence_id().is_none());
        let master = master_idx.map(|i| &self.items[i]);

        // Normalise override ids to the master's form so they key consistently.
        let key_of = |t: &IcalTime| match master {
            Some(m) => m.in_anchor_form(t).recurrence_key(),
            None => t.recurrence_key(),
        };
        let overrides: HashMap<i64, usize> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, it)| it.recurrence_id().map(|r| (key_of(&r), i)))
            .collect();

        let mut excluded: HashSet<i64> = HashSet::new();
        if let (Some(mi), Some(m)) = (master_idx, master) {
            excluded = m.exdates().iter().map(key_of).collect();
            if m.is_recurring() {
                let duration = m.occurrence_duration();
                let pad = duration
                    .map(|d| d.approx())
                    .filter(|d| *d > Duration::zero())
                    .unwrap_or_default();
                for rid in instances(m, from - pad, to, local_tz)? {
                    if overrides.contains_key(&rid.recurrence_key()) {
                        continue;
                    }
                    let (start, end) = if m.start().is_some() {
                        let end = duration.map(|d| rid.add(&d));
                        (Some(rid.clone()), end)
                    } else {
                        (None, Some(rid.clone())) // todo anchored on DUE
                    };
                    let occ = Occurrence {
                        item_index: mi,
                        recurrence_id: Some(rid),
                        start,
                        end,
                        is_override: false,
                    };
                    if overlaps(&occ, from, to, local_tz) {
                        out.push(occ);
                    }
                }
            } else {
                let occ = Occurrence {
                    item_index: mi,
                    recurrence_id: None,
                    start: m.start(),
                    end: m.end(),
                    is_override: false,
                };
                if overlaps(&occ, from, to, local_tz) {
                    out.push(occ);
                }
            }
        }

        for (key, &i) in &overrides {
            if excluded.contains(key) {
                continue;
            }
            let it = &self.items[i];
            let occ = Occurrence {
                item_index: i,
                recurrence_id: it.recurrence_id(),
                start: it.start(),
                end: it.end(),
                is_override: true,
            };
            if overlaps(&occ, from, to, local_tz) {
                out.push(occ);
            }
        }

        out.sort_by_key(|o| {
            o.start
                .as_ref()
                .or(o.end.as_ref())
                .map(|t| t.to_utc(local_tz))
        });
        Ok(out)
    }
}

fn overlaps(o: &Occurrence, from: DateTime<Utc>, to: DateTime<Utc>, tz: Tz) -> bool {
    let (s, e) = o.instants(tz);
    let Some(s) = s.or(e) else { return false };
    let e = e.unwrap_or(s);
    if e <= s {
        s >= from && s < to
    } else {
        s < to && e > from
    }
}

/// The recurrence ids (in the master's DTSTART form) of every instance of `master`
/// whose start lies in `[from, to]`, EXDATEs removed, overrides *not* applied.
pub fn instances(
    master: &Item,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    local_tz: Tz,
) -> Result<Vec<IcalTime>, RecurrenceError> {
    let Some(anchor) = master.anchor() else {
        return Ok(Vec::new());
    };
    let frame = Frame::of(&anchor);
    let lo = frame.window(from, local_tz) - Duration::days(1);
    let hi = frame.window(to, local_tz) + Duration::days(1);
    let in_range = |t: &IcalTime| {
        let i = t.to_utc(local_tz);
        i >= from && i <= to
    };

    let mut set: BTreeMap<i64, IcalTime> = BTreeMap::new();
    if in_range(&anchor) {
        set.insert(anchor.recurrence_key(), anchor.clone());
    }

    if let Some(rule) = master.rrule() {
        let dt_start = frame.to_rr(&anchor, local_tz);
        let raw = rule.without_until();
        let mut rr: rrule::RRule<rrule::Unvalidated> =
            raw.parse()
                .map_err(|e: rrule::RRuleError| RecurrenceError::InvalidRule {
                    rule: rule.to_string(),
                    reason: e.to_string(),
                })?;
        let mut until_before_start = false;
        if let Some(until) = rule.until() {
            let u = match &until {
                // A DATE UNTIL on a timed series includes that whole day.
                IcalTime::Date(d) if !anchor.is_date() => frame.to_rr(
                    &anchor
                        .with_naive_local(d.and_time(NaiveTime::from_hms_opt(23, 59, 59).unwrap())),
                    local_tz,
                ),
                _ => frame.to_rr(&until, local_tz),
            };
            until_before_start = u < dt_start;
            rr = rr.until(u.with_timezone(&rrule::Tz::UTC));
        }
        if !until_before_start {
            let set_rr = rr
                .build(dt_start)
                .map_err(|e| RecurrenceError::InvalidRule {
                    rule: rule.to_string(),
                    reason: e.to_string(),
                })?;
            let dates = set_rr.after(lo).before(hi).all(MAX_INSTANCES).dates;
            for d in dates {
                let t = frame.rr_to_ical(&anchor, d);
                if in_range(&t) {
                    set.insert(t.recurrence_key(), t);
                }
            }
        }
    }

    for r in master.rdates() {
        let r = master.in_anchor_form(&r);
        if in_range(&r) {
            set.insert(r.recurrence_key(), r);
        }
    }
    for ex in master.exdates() {
        set.remove(&master.in_anchor_form(&ex).recurrence_key());
    }
    Ok(set.into_values().collect())
}

/// Whether `recurrence_id` is an instance of `master`'s series.
pub fn is_instance(master: &Item, recurrence_id: &IcalTime, local_tz: Tz) -> bool {
    let rid = master.in_anchor_form(recurrence_id);
    let at = rid.to_utc(local_tz);
    instances(
        master,
        at - Duration::seconds(1),
        at + Duration::seconds(1),
        local_tz,
    )
    .map(|v| v.iter().any(|t| t.recurrence_key() == rid.recurrence_key()))
    .unwrap_or(false)
}

/// The number of instances strictly before `recurrence_id`.
pub(crate) fn count_before(
    master: &Item,
    recurrence_id: &IcalTime,
    local_tz: Tz,
) -> Result<usize, RecurrenceError> {
    let Some(anchor) = master.anchor() else {
        return Ok(0);
    };
    let rid = master.in_anchor_form(recurrence_id);
    let start = anchor.to_utc(local_tz).min(rid.to_utc(local_tz)) - Duration::days(2);
    Ok(instances(master, start, rid.to_utc(local_tz), local_tz)?
        .into_iter()
        .filter(|t| t.recurrence_key() < rid.recurrence_key())
        .count())
}

/// How a series' times map to the expansion engine.
#[derive(Clone, Copy)]
enum Frame {
    /// Wall-clock times (all-day, floating, unknown TZID), expanded as if UTC.
    WallClock,
    /// Times in a real zone.
    Zone(Tz),
}

impl Frame {
    fn of(anchor: &IcalTime) -> Self {
        match anchor {
            IcalTime::Utc(_) => Frame::Zone(Tz::UTC),
            IcalTime::Zoned { .. } => anchor.timezone().map_or(Frame::WallClock, Frame::Zone),
            _ => Frame::WallClock,
        }
    }

    fn rr_tz(self) -> rrule::Tz {
        match self {
            Frame::WallClock => rrule::Tz::UTC,
            Frame::Zone(tz) => rrule::Tz::Tz(tz),
        }
    }

    fn naive_to_rr(self, n: NaiveDateTime) -> DateTime<rrule::Tz> {
        self.rr_tz().from_utc_datetime(&n)
    }

    /// An instant (window bound) in engine terms.
    fn window(self, t: DateTime<Utc>, local_tz: Tz) -> DateTime<rrule::Tz> {
        match self {
            Frame::WallClock => self.naive_to_rr(t.with_timezone(&local_tz).naive_local()),
            Frame::Zone(_) => t.with_timezone(&self.rr_tz()),
        }
    }

    fn to_rr(self, t: &IcalTime, local_tz: Tz) -> DateTime<rrule::Tz> {
        match self {
            Frame::WallClock => match t {
                IcalTime::Utc(_) => self.window(t.to_utc(local_tz), local_tz),
                IcalTime::Zoned { .. } if t.timezone().is_some() => {
                    self.window(t.to_utc(local_tz), local_tz)
                }
                _ => self.naive_to_rr(t.naive_local()),
            },
            Frame::Zone(tz) => t.to_utc(tz).with_timezone(&self.rr_tz()),
        }
    }

    fn rr_to_ical(self, anchor: &IcalTime, d: DateTime<rrule::Tz>) -> IcalTime {
        match (self, anchor) {
            (_, IcalTime::Utc(_)) => IcalTime::Utc(d.with_timezone(&Utc)),
            (Frame::WallClock, _) => anchor.with_naive_local(d.naive_utc()),
            (Frame::Zone(tz), _) => anchor.with_naive_local(d.with_timezone(&tz).naive_local()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ical::RecurRule;
    use chrono::NaiveDate;

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }
    fn utc(s: &str) -> DateTime<Utc> {
        dt(s).and_utc()
    }
    fn parse(ics_body: &str) -> CalendarObject {
        CalendarObject::parse(&format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{}END:VCALENDAR\r\n",
            ics_body.replace('\n', "\r\n")
        ))
        .unwrap()
    }

    #[test]
    fn weekly_zoned_series_keeps_local_time_across_dst() {
        let obj = parse(
            "BEGIN:VEVENT\nUID:1\nDTSTART;TZID=Europe/Berlin:20260316T090000\nDTEND;TZID=Europe/Berlin:20260316T100000\nRRULE:FREQ=WEEKLY;COUNT=4\nEND:VEVENT\n",
        );
        let occ = obj
            .occurrences(utc("2026-03-01 00:00"), utc("2026-05-01 00:00"), Tz::UTC)
            .unwrap();
        assert_eq!(occ.len(), 4);
        let hours: Vec<String> = occ
            .iter()
            .map(|o| {
                o.start
                    .as_ref()
                    .unwrap()
                    .to_utc(Tz::UTC)
                    .format("%m-%d %H:%M")
                    .to_string()
            })
            .collect();
        // CET (UTC+1) before 29 March, CEST (UTC+2) after.
        assert_eq!(
            hours,
            ["03-16 08:00", "03-23 08:00", "03-30 07:00", "04-06 07:00"]
        );
        assert_eq!(
            occ[2].end.as_ref().unwrap().naive_local(),
            dt("2026-03-30 10:00")
        );
    }

    #[test]
    fn exdates_overrides_and_rdates() {
        let obj = parse(
            "BEGIN:VEVENT\nUID:1\nDTSTART:20260105T090000Z\nDURATION:PT1H\nRRULE:FREQ=DAILY;COUNT=5\nEXDATE:20260106T090000Z\nRDATE:20260120T150000Z\nSUMMARY:Daily\nEND:VEVENT\nBEGIN:VEVENT\nUID:1\nRECURRENCE-ID:20260107T090000Z\nDTSTART:20260107T130000Z\nDTEND:20260107T140000Z\nSUMMARY:Moved\nEND:VEVENT\n",
        );
        let occ = obj
            .occurrences(utc("2026-01-01 00:00"), utc("2026-02-01 00:00"), Tz::UTC)
            .unwrap();
        let starts: Vec<String> = occ
            .iter()
            .map(|o| o.start.as_ref().unwrap().value_string())
            .collect();
        assert_eq!(
            starts,
            [
                "20260105T090000Z",
                "20260107T130000Z",
                "20260108T090000Z",
                "20260109T090000Z",
                "20260120T150000Z"
            ]
        );
        assert!(occ[1].is_override);
        assert_eq!(obj.items[occ[1].item_index].summary().unwrap(), "Moved");
        assert_eq!(
            occ[1].recurrence_id.as_ref().unwrap().value_string(),
            "20260107T090000Z"
        );
    }

    #[test]
    fn override_moved_into_window_is_found() {
        let obj = parse(
            "BEGIN:VEVENT\nUID:1\nDTSTART:20260105T090000Z\nRRULE:FREQ=WEEKLY\nEND:VEVENT\nBEGIN:VEVENT\nUID:1\nRECURRENCE-ID:20260112T090000Z\nDTSTART:20260301T090000Z\nEND:VEVENT\n",
        );
        let occ = obj
            .occurrences(utc("2026-03-01 00:00"), utc("2026-03-02 00:00"), Tz::UTC)
            .unwrap();
        // 1 March is a Sunday: only the override moved there from 12 January shows.
        assert_eq!(occ.len(), 1);
        assert!(occ[0].is_override);
    }

    #[test]
    fn all_day_yearly_and_multi_day_overlap() {
        let obj = parse(
            "BEGIN:VEVENT\nUID:b\nDTSTART;VALUE=DATE:20200228\nDTEND;VALUE=DATE:20200302\nRRULE:FREQ=YEARLY\nSUMMARY:Trip\nEND:VEVENT\n",
        );
        // Viewing only 1 March 2026 in Tokyo still shows the trip that began on 28 Feb.
        let tz = Tz::Asia__Tokyo;
        let from = IcalTime::Date(NaiveDate::from_ymd_opt(2026, 3, 1).unwrap()).to_utc(tz);
        let occ = obj.occurrences(from, from + Duration::days(1), tz).unwrap();
        assert_eq!(occ.len(), 1);
        assert!(occ[0].is_all_day());
        assert_eq!(
            occ[0].start,
            Some(IcalTime::Date(
                NaiveDate::from_ymd_opt(2026, 2, 28).unwrap()
            ))
        );
        assert_eq!(
            occ[0].end,
            Some(IcalTime::Date(NaiveDate::from_ymd_opt(2026, 3, 3).unwrap()))
        );
    }

    #[test]
    fn until_forms() {
        // Floating UNTIL on a zoned series (common in the wild) and DATE UNTIL on timed.
        for until in ["20260108T090000", "20260108"] {
            let obj = parse(&format!(
                "BEGIN:VEVENT\nUID:1\nDTSTART;TZID=America/New_York:20260105T090000\nRRULE:FREQ=DAILY;UNTIL={until}\nEND:VEVENT\n"
            ));
            let occ = obj
                .occurrences(utc("2026-01-01 00:00"), utc("2026-02-01 00:00"), Tz::UTC)
                .unwrap();
            assert_eq!(occ.len(), 4, "UNTIL={until}");
        }
    }

    #[test]
    fn non_recurring_and_undated() {
        let obj = parse("BEGIN:VTODO\nUID:t\nSUMMARY:no dates\nEND:VTODO\n");
        assert!(
            obj.occurrences(utc("2000-01-01 00:00"), utc("2100-01-01 00:00"), Tz::UTC)
                .unwrap()
                .is_empty()
        );
        let obj = parse(
            "BEGIN:VTODO\nUID:t\nDUE;VALUE=DATE:20260110\nRRULE:FREQ=MONTHLY;COUNT=3\nEND:VTODO\n",
        );
        let occ = obj
            .occurrences(utc("2026-01-01 00:00"), utc("2026-12-01 00:00"), Tz::UTC)
            .unwrap();
        assert_eq!(occ.len(), 3);
        assert!(occ[0].start.is_none());
        assert_eq!(occ[2].end.as_ref().unwrap().value_string(), "20260310");
    }

    #[test]
    fn instance_helpers() {
        let mut m = Item::new_event(
            "x",
            IcalTime::Utc(utc("2026-01-05 09:00")),
            IcalTime::Utc(utc("2026-01-05 10:00")),
        );
        m.set_rrule(Some(&RecurRule::new("DAILY")));
        assert!(is_instance(
            &m,
            &IcalTime::Utc(utc("2026-02-05 09:00")),
            Tz::UTC
        ));
        assert!(!is_instance(
            &m,
            &IcalTime::Utc(utc("2026-02-05 10:00")),
            Tz::UTC
        ));
        assert_eq!(
            count_before(&m, &IcalTime::Utc(utc("2026-01-15 09:00")), Tz::UTC).unwrap(),
            10
        );
    }
}
