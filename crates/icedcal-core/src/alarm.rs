//! Alarms (VALARM): when an event or todo reminds you, and of what.
//!
//! [`Alarm`] wraps a VALARM component the same way [`Item`] wraps a VEVENT, so
//! properties we do not model (ATTACH, ATTENDEE, ACKNOWLEDGED, X-…) survive edits.
//! [`CalendarObject::alarms_between`] works out which alarms go off in a time range,
//! for every occurrence of a series.

use chrono::{DateTime, Duration, Utc};
use chrono_tz::Tz;

use crate::expand::{Occurrence, RecurrenceError};
use crate::ical::{Component, IcalDuration, IcalTime, Property};
use crate::model::{CalendarObject, Item, ItemKind};

/// How many repeats of one alarm are honoured (REPEAT), to bound the work.
const MAX_REPEAT: u32 = 100;

/// What a relative trigger is measured from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Related {
    /// DTSTART (the default).
    Start,
    /// DTEND for events, DUE for todos.
    End,
}

/// When an alarm goes off.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Trigger {
    /// An offset from the start or end of each occurrence; negative is before. The day
    /// part is nominal (wall clock), the time part exact.
    Relative {
        offset: IcalDuration,
        related: Related,
    },
    /// A fixed moment. It applies once, not once per occurrence.
    Absolute(DateTime<Utc>),
}

impl Trigger {
    /// `offset` before (negative) or after the start.
    pub fn from_start(offset: IcalDuration) -> Self {
        Trigger::Relative {
            offset,
            related: Related::Start,
        }
    }

    fn to_property(self) -> Property {
        match self {
            Trigger::Relative { offset, related } => {
                let p = Property::new("TRIGGER", offset.to_string());
                match related {
                    Related::Start => p,
                    Related::End => p.with_param("RELATED", "END"),
                }
            }
            Trigger::Absolute(at) => IcalTime::Utc(at)
                .to_property("TRIGGER")
                .with_param("VALUE", "DATE-TIME"),
        }
    }

    fn from_property(p: &Property) -> Option<Self> {
        let absolute = p
            .param("VALUE")
            .is_some_and(|v| v.eq_ignore_ascii_case("DATE-TIME"));
        if absolute {
            // RFC 5545 asks for UTC; a floating value is read as UTC rather than dropped.
            return IcalTime::from_property(p)
                .ok()
                .map(|t| Trigger::Absolute(t.to_utc(Tz::UTC)));
        }
        let offset = IcalDuration::parse(&p.value)?;
        let related = match p.param("RELATED") {
            Some(r) if r.eq_ignore_ascii_case("END") => Related::End,
            _ => Related::Start,
        };
        Some(Trigger::Relative { offset, related })
    }
}

/// What an alarm does: `DISPLAY`, `AUDIO`, `EMAIL`, or another value kept as written.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    Display,
    Audio,
    Email,
    Other(String),
}

impl Action {
    fn parse(s: &str) -> Self {
        match s.trim().to_ascii_uppercase().as_str() {
            "DISPLAY" => Action::Display,
            "AUDIO" => Action::Audio,
            "EMAIL" => Action::Email,
            other => Action::Other(other.to_string()),
        }
    }
}

/// One VALARM.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alarm {
    component: Component,
}

impl Alarm {
    /// A new alarm that shows a message, with a fresh UID (RFC 9074).
    pub fn display(trigger: Trigger, description: &str) -> Self {
        let mut c = Component::new("VALARM");
        c.add_property(Property::new("UID", uuid::Uuid::new_v4().to_string()));
        c.add_property(Property::new("ACTION", "DISPLAY"));
        c.add_property(trigger.to_property());
        c.set_text("DESCRIPTION", Some(description));
        Self { component: c }
    }

    /// Wrap an existing VALARM component.
    pub fn from_component(component: Component) -> Option<Self> {
        component
            .name
            .eq_ignore_ascii_case("VALARM")
            .then_some(Self { component })
    }

    pub fn component(&self) -> &Component {
        &self.component
    }

    /// Raw access for anything not modelled here.
    pub fn component_mut(&mut self) -> &mut Component {
        &mut self.component
    }

    pub fn into_component(self) -> Component {
        self.component
    }

    /// ACTION; `DISPLAY` if missing, as most clients read it.
    pub fn action(&self) -> Action {
        self.component
            .property("ACTION")
            .map_or(Action::Display, |p| Action::parse(&p.value))
    }

    /// TRIGGER; `None` if it is missing or unreadable (such an alarm never goes off).
    pub fn trigger(&self) -> Option<Trigger> {
        self.component
            .property("TRIGGER")
            .and_then(Trigger::from_property)
    }

    pub fn set_trigger(&mut self, trigger: Trigger) {
        self.component.set_property(trigger.to_property());
    }

    pub fn description(&self) -> Option<String> {
        self.component.text("DESCRIPTION")
    }

    pub fn set_description(&mut self, v: Option<&str>) {
        self.component.set_text("DESCRIPTION", v);
    }

    /// REPEAT and DURATION: how many more times it goes off, and how far apart. Both
    /// must be present (RFC 5545 §3.6.6), else it goes off once.
    pub fn repeat(&self) -> Option<(u32, IcalDuration)> {
        let n: u32 = self
            .component
            .property("REPEAT")?
            .value
            .trim()
            .parse()
            .ok()?;
        let every = IcalDuration::parse(&self.component.property("DURATION")?.value)?;
        (n > 0 && !every.is_zero() && !every.negative).then_some((n.min(MAX_REPEAT), every))
    }

    /// Every moment this alarm goes off for an occurrence, earliest first.
    ///
    /// All-day and floating times are read in `local_tz`. A todo with only a DUE takes
    /// it as its start too, and one with only a DTSTART takes that as its end, as most
    /// clients do.
    pub fn fire_times(&self, occurrence: &Occurrence, local_tz: Tz) -> Vec<DateTime<Utc>> {
        let Some(first) = self.first_time(occurrence, local_tz) else {
            return Vec::new();
        };
        let mut out = vec![first];
        if let Some((n, every)) = self.repeat() {
            let step = every.approx();
            out.extend((1..=n as i32).map(|k| first + step * k));
        }
        out
    }

    fn first_time(&self, occurrence: &Occurrence, local_tz: Tz) -> Option<DateTime<Utc>> {
        match self.trigger()? {
            Trigger::Absolute(at) => Some(at),
            Trigger::Relative { offset, related } => {
                let (start, end) = (occurrence.start.as_ref(), occurrence.end.as_ref());
                let base = match related {
                    Related::Start => start.or(end),
                    Related::End => end.or(start),
                }?;
                Some(offset_from(base, &offset, local_tz))
            }
        }
    }
}

/// `base + offset` as an instant. A DATE is midnight on the wall clock, so that
/// `-PT15H` on an all-day event means 09:00 the day before.
fn offset_from(base: &IcalTime, offset: &IcalDuration, local_tz: Tz) -> DateTime<Utc> {
    let base = match base {
        IcalTime::Date(d) => IcalTime::Floating(d.and_time(chrono::NaiveTime::MIN)),
        other => other.clone(),
    };
    base.add(offset).to_utc(local_tz)
}

impl Item {
    /// The item's VALARMs, in order.
    pub fn alarms(&self) -> Vec<Alarm> {
        self.component()
            .children_named("VALARM")
            .cloned()
            .filter_map(Alarm::from_component)
            .collect()
    }

    /// Replace every VALARM with `alarms`; other sub-components stay.
    pub fn set_alarms(&mut self, alarms: Vec<Alarm>) {
        let c = self.component_mut();
        c.components
            .retain(|k| !k.name.eq_ignore_ascii_case("VALARM"));
        c.components
            .extend(alarms.into_iter().map(Alarm::into_component));
    }

    /// Whether alarms still apply: not for cancelled items or finished todos.
    fn alarms_live(&self) -> bool {
        let cancelled = self.status().as_deref() == Some("CANCELLED");
        let done = self.kind() == ItemKind::Todo && self.is_completed();
        !cancelled && !done
    }
}

/// An alarm going off.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DueAlarm {
    pub at: DateTime<Utc>,
    /// Index into [`CalendarObject::items`] of the item the alarm belongs to.
    pub item_index: usize,
    /// Index into that item's [`Item::alarms`].
    pub alarm_index: usize,
    /// The occurrence it reminds of; `None` for a fixed-time alarm on a series.
    pub occurrence: Option<Occurrence>,
}

impl CalendarObject {
    /// Every alarm that goes off in `[from, to)`, earliest first. Only display and
    /// audio alarms count unless `all_actions`; emails are the server's to send.
    pub fn alarms_between(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        local_tz: Tz,
        all_actions: bool,
    ) -> Result<Vec<DueAlarm>, RecurrenceError> {
        let wanted =
            |a: &Alarm| all_actions || matches!(a.action(), Action::Display | Action::Audio);
        let alarms: Vec<Vec<Alarm>> = self
            .items
            .iter()
            .map(|it| {
                if it.alarms_live() {
                    it.alarms()
                } else {
                    Vec::new()
                }
            })
            .collect();

        // How far before (lead) or after (lag) an occurrence its alarms can go off, so
        // the occurrences to look at are those near the range, widened by that much.
        let (mut lead, mut lag) = (Duration::zero(), Duration::zero());
        let mut any_relative = false;
        for a in alarms.iter().flatten().filter(|a| wanted(a)) {
            if let Some(Trigger::Relative { offset, .. }) = a.trigger() {
                any_relative = true;
                let o = offset.approx();
                let span = a
                    .repeat()
                    .map(|(n, d)| d.approx() * n as i32)
                    .unwrap_or_default();
                lead = lead.max(-o);
                lag = lag.max(o + span);
            }
        }

        let mut out = Vec::new();
        let in_range = |t: &DateTime<Utc>| *t >= from && *t < to;
        if any_relative {
            // A day of slack covers wall-clock days that are not 24 hours long.
            let slack = Duration::days(1);
            let occs = self.occurrences(from - lag - slack, to + lead + slack, local_tz)?;
            for occ in occs {
                for (ai, a) in alarms[occ.item_index].iter().enumerate() {
                    if !wanted(a) || !matches!(a.trigger(), Some(Trigger::Relative { .. })) {
                        continue;
                    }
                    for at in a.fire_times(&occ, local_tz).into_iter().filter(in_range) {
                        out.push(DueAlarm {
                            at,
                            item_index: occ.item_index,
                            alarm_index: ai,
                            occurrence: Some(occ.clone()),
                        });
                    }
                }
            }
        }

        for (ii, item) in self.items.iter().enumerate() {
            for (ai, a) in alarms[ii].iter().enumerate() {
                if !wanted(a) || !matches!(a.trigger(), Some(Trigger::Absolute(_))) {
                    continue;
                }
                let occurrence = (!item.is_recurring()).then(|| Occurrence {
                    item_index: ii,
                    recurrence_id: item.recurrence_id(),
                    start: item.start(),
                    end: item.end(),
                    is_override: item.recurrence_id().is_some(),
                });
                // Times do not depend on the occurrence for a fixed trigger.
                let probe = occurrence.clone().unwrap_or(Occurrence {
                    item_index: ii,
                    recurrence_id: None,
                    start: None,
                    end: None,
                    is_override: false,
                });
                for at in a.fire_times(&probe, local_tz).into_iter().filter(in_range) {
                    out.push(DueAlarm {
                        at,
                        item_index: ii,
                        alarm_index: ai,
                        occurrence: occurrence.clone(),
                    });
                }
            }
        }

        out.sort_by(|a, b| {
            a.at.cmp(&b.at)
                .then(a.item_index.cmp(&b.item_index))
                .then(a.alarm_index.cmp(&b.alarm_index))
        });
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn utc(s: &str) -> DateTime<Utc> {
        Utc.from_utc_datetime(&chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap())
    }

    fn parse(body: &str) -> CalendarObject {
        let ics = format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:t\r\n{body}END:VCALENDAR\r\n")
            .replace('\n', "\r\n")
            .replace("\r\r\n", "\r\n");
        CalendarObject::parse(&ics).unwrap()
    }

    fn times(obj: &CalendarObject, from: &str, to: &str, tz: Tz) -> Vec<String> {
        obj.alarms_between(utc(from), utc(to), tz, false)
            .unwrap()
            .iter()
            .map(|d| d.at.format("%Y-%m-%d %H:%M").to_string())
            .collect()
    }

    #[test]
    fn reads_and_writes_triggers() {
        let obj = parse(
            "BEGIN:VEVENT\nUID:1\nDTSTART:20260105T090000Z\nDTEND:20260105T100000Z\n\
             BEGIN:VALARM\nACTION:DISPLAY\nTRIGGER:-PT15M\nDESCRIPTION:x\nX-KEEP:1\nEND:VALARM\n\
             BEGIN:VALARM\nACTION:EMAIL\nTRIGGER;RELATED=END:PT5M\nEND:VALARM\n\
             BEGIN:VALARM\nACTION:AUDIO\nTRIGGER;VALUE=DATE-TIME:20260104T180000Z\nEND:VALARM\n\
             END:VEVENT\n",
        );
        let alarms = obj.items[0].alarms();
        assert_eq!(alarms.len(), 3);
        assert_eq!(alarms[0].action(), Action::Display);
        assert_eq!(
            alarms[0].trigger(),
            Some(Trigger::from_start(IcalDuration::parse("-PT15M").unwrap()))
        );
        assert_eq!(
            alarms[1].trigger(),
            Some(Trigger::Relative {
                offset: IcalDuration::parse("PT5M").unwrap(),
                related: Related::End
            })
        );
        assert_eq!(
            alarms[2].trigger(),
            Some(Trigger::Absolute(utc("2026-01-04 18:00")))
        );

        let mut item = obj.items[0].clone();
        let mut first = alarms[0].clone();
        first.set_trigger(Trigger::from_start(IcalDuration::parse("-PT1H").unwrap()));
        item.set_alarms(vec![
            first,
            Alarm::display(Trigger::Absolute(utc("2026-01-05 08:00")), "Reminder"),
        ]);
        let ics = CalendarObject::new(item).to_ics();
        assert!(ics.contains("TRIGGER:-PT1H\r\n"), "{ics}");
        assert!(
            ics.contains("X-KEEP:1"),
            "unknown properties survive: {ics}"
        );
        assert!(
            ics.contains("TRIGGER;VALUE=DATE-TIME:20260105T080000Z"),
            "{ics}"
        );
        assert!(!ics.contains("EMAIL"));
        let back = CalendarObject::parse(&ics).unwrap();
        assert_eq!(back.items[0].alarms().len(), 2);
    }

    #[test]
    fn each_occurrence_of_a_series_alarms() {
        let tz: Tz = "Europe/Berlin".parse().unwrap();
        let obj = parse(
            "BEGIN:VEVENT\nUID:1\nDTSTART;TZID=Europe/Berlin:20260323T090000\nDURATION:PT1H\nRRULE:FREQ=WEEKLY;COUNT=3\n\
             BEGIN:VALARM\nACTION:DISPLAY\nTRIGGER:-PT10M\nDESCRIPTION:x\nEND:VALARM\nEND:VEVENT\n\
             BEGIN:VEVENT\nUID:1\nRECURRENCE-ID;TZID=Europe/Berlin:20260330T090000\nDTSTART;TZID=Europe/Berlin:20260330T110000\nDURATION:PT1H\n\
             BEGIN:VALARM\nACTION:DISPLAY\nTRIGGER:-PT1H\nDESCRIPTION:x\nEND:VALARM\nEND:VEVENT\n",
        );
        // Berlin moves to summer time on 29 March: 08:50 CET, then the override's
        // own alarm at 10:00 CEST, then 08:50 CEST.
        assert_eq!(
            times(&obj, "2026-03-01 00:00", "2026-05-01 00:00", tz),
            ["2026-03-23 07:50", "2026-03-30 08:00", "2026-04-06 06:50"]
        );
        // The range is half-open, and an alarm before the occurrence's day is found.
        assert_eq!(
            times(&obj, "2026-03-23 07:50", "2026-03-23 07:51", tz),
            ["2026-03-23 07:50"]
        );
        assert!(times(&obj, "2026-03-23 07:51", "2026-03-23 09:00", tz).is_empty());
        let due = obj
            .alarms_between(utc("2026-03-30 00:00"), utc("2026-03-31 00:00"), tz, false)
            .unwrap();
        assert_eq!(due[0].item_index, 1);
        assert!(due[0].occurrence.as_ref().unwrap().is_override);
    }

    #[test]
    fn all_day_alarms_follow_the_wall_clock() {
        let tz: Tz = "America/New_York".parse().unwrap();
        let obj = parse(
            "BEGIN:VEVENT\nUID:1\nDTSTART;VALUE=DATE:20261224\nDTEND;VALUE=DATE:20261225\n\
             BEGIN:VALARM\nACTION:DISPLAY\nTRIGGER:-PT15H\nDESCRIPTION:x\nEND:VALARM\n\
             BEGIN:VALARM\nACTION:DISPLAY\nTRIGGER:PT9H\nDESCRIPTION:x\nREPEAT:2\nDURATION:PT30M\nEND:VALARM\n\
             BEGIN:VALARM\nACTION:DISPLAY\nTRIGGER:-P1W\nDESCRIPTION:x\nEND:VALARM\nEND:VEVENT\n",
        );
        // 09:00 the day before, 09:00 on the day (and twice more), a week before at 00:00.
        assert_eq!(
            times(&obj, "2026-12-01 00:00", "2027-01-01 00:00", tz),
            [
                "2026-12-17 05:00",
                "2026-12-23 14:00",
                "2026-12-24 14:00",
                "2026-12-24 14:30",
                "2026-12-24 15:00"
            ]
        );
    }

    #[test]
    fn todos_and_what_does_not_alarm() {
        let tz = Tz::UTC;
        let obj = parse(
            "BEGIN:VTODO\nUID:t\nDUE:20260110T170000Z\n\
             BEGIN:VALARM\nACTION:DISPLAY\nTRIGGER;RELATED=END:-PT1H\nDESCRIPTION:x\nEND:VALARM\n\
             BEGIN:VALARM\nACTION:DISPLAY\nTRIGGER:-PT2H\nDESCRIPTION:x\nEND:VALARM\n\
             BEGIN:VALARM\nACTION:EMAIL\nTRIGGER:-PT3H\nEND:VALARM\nEND:VTODO\n",
        );
        // Relative to the due time either way; email left to the server.
        assert_eq!(
            times(&obj, "2026-01-10 00:00", "2026-01-11 00:00", tz),
            ["2026-01-10 15:00", "2026-01-10 16:00"]
        );
        assert_eq!(
            obj.alarms_between(utc("2026-01-10 00:00"), utc("2026-01-11 00:00"), tz, true)
                .unwrap()
                .len(),
            3
        );

        let mut done = obj.clone();
        done.items[0].set_completed(true);
        assert!(times(&done, "2026-01-10 00:00", "2026-01-11 00:00", tz).is_empty());

        let cancelled = parse(
            "BEGIN:VEVENT\nUID:c\nDTSTART:20260110T170000Z\nSTATUS:CANCELLED\n\
             BEGIN:VALARM\nACTION:DISPLAY\nTRIGGER:-PT1H\nDESCRIPTION:x\nEND:VALARM\nEND:VEVENT\n",
        );
        assert!(times(&cancelled, "2026-01-10 00:00", "2026-01-11 00:00", tz).is_empty());
    }

    #[test]
    fn a_fixed_alarm_on_a_series_goes_off_once() {
        let obj = parse(
            "BEGIN:VEVENT\nUID:1\nDTSTART:20260105T090000Z\nDURATION:PT1H\nRRULE:FREQ=DAILY\n\
             BEGIN:VALARM\nACTION:DISPLAY\nTRIGGER;VALUE=DATE-TIME:20260107T080000Z\nDESCRIPTION:x\nEND:VALARM\nEND:VEVENT\n",
        );
        let due = obj
            .alarms_between(
                utc("2026-01-01 00:00"),
                utc("2026-02-01 00:00"),
                Tz::UTC,
                false,
            )
            .unwrap();
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].at, utc("2026-01-07 08:00"));
        assert!(due[0].occurrence.is_none());
    }
}
