//! Typed access to events and todos.
//!
//! [`Item`] wraps a VEVENT or VTODO [`Component`] and reads/writes its properties in
//! place, so anything we do not model (attendees, alarms, X- properties written by
//! other clients) is preserved when an item is edited and uploaded again.
//!
//! [`CalendarObject`] is one CalDAV resource: a VCALENDAR holding one UID, i.e. a
//! master item plus any overridden occurrences (RECURRENCE-ID), and its VTIMEZONEs.

use std::collections::BTreeSet;

use chrono::{DateTime, Datelike, NaiveDate, Utc};
use chrono_tz::Tz;

use crate::ical::{
    Component, IcalDuration, IcalTime, ParseError, Property, RecurRule, resolve_tzid, vtimezone,
};

pub const PRODID: &str = "-//IcedCal//IcedCal 0.1//EN";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ItemKind {
    Event,
    Todo,
}

impl ItemKind {
    pub fn component_name(self) -> &'static str {
        match self {
            ItemKind::Event => "VEVENT",
            ItemKind::Todo => "VTODO",
        }
    }

    pub fn from_component_name(name: &str) -> Option<Self> {
        match name.to_ascii_uppercase().as_str() {
            "VEVENT" => Some(ItemKind::Event),
            "VTODO" => Some(ItemKind::Todo),
            _ => None,
        }
    }
}

/// A VEVENT or VTODO.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    component: Component,
}

/// Properties that describe *when* an item happens or how it recurs; everything else
/// is "content". Edits treat the two groups differently.
pub(crate) const TIMING_PROPS: &[&str] = &[
    "DTSTART",
    "DTEND",
    "DURATION",
    "DUE",
    "RRULE",
    "RDATE",
    "EXDATE",
    "EXRULE",
    "RECURRENCE-ID",
];

/// Bookkeeping properties that are rewritten on every change.
pub(crate) const META_PROPS: &[&str] = &["UID", "DTSTAMP", "LAST-MODIFIED", "SEQUENCE", "CREATED"];

impl Item {
    /// A new event with a fresh UID.
    pub fn new_event(summary: &str, start: IcalTime, end: IcalTime) -> Self {
        let mut item = Self::new_blank(ItemKind::Event);
        item.set_summary(Some(summary));
        item.set_start(Some(start));
        item.set_end(Some(end));
        item
    }

    /// A new all-day event covering `first..=last` (DTEND is exclusive, so it is
    /// written as the day after `last`).
    pub fn new_all_day_event(summary: &str, first: NaiveDate, last: NaiveDate) -> Self {
        let end = last.succ_opt().unwrap_or(last);
        Self::new_event(summary, IcalTime::Date(first), IcalTime::Date(end))
    }

    /// A new todo with a fresh UID and no dates.
    pub fn new_todo(summary: &str) -> Self {
        let mut item = Self::new_blank(ItemKind::Todo);
        item.set_summary(Some(summary));
        item.component
            .set_property(Property::new("STATUS", "NEEDS-ACTION"));
        item
    }

    fn new_blank(kind: ItemKind) -> Self {
        let mut c = Component::new(kind.component_name());
        let now = IcalTime::Utc(now_secs()).value_string();
        c.add_property(Property::new("UID", uuid::Uuid::new_v4().to_string()));
        c.add_property(Property::new("DTSTAMP", now.clone()));
        c.add_property(Property::new("CREATED", now.clone()));
        c.add_property(Property::new("LAST-MODIFIED", now));
        Self { component: c }
    }

    /// Wrap an existing VEVENT/VTODO component.
    pub fn from_component(component: Component) -> Option<Self> {
        ItemKind::from_component_name(&component.name)?;
        Some(Self { component })
    }

    pub fn component(&self) -> &Component {
        &self.component
    }

    /// Raw access for anything not modelled here (attendees, alarms, X- props).
    pub fn component_mut(&mut self) -> &mut Component {
        &mut self.component
    }

    pub fn into_component(self) -> Component {
        self.component
    }

    pub fn kind(&self) -> ItemKind {
        ItemKind::from_component_name(&self.component.name).expect("checked on construction")
    }

    pub fn uid(&self) -> Option<&str> {
        self.component.property("UID").map(|p| p.value.as_str())
    }

    pub fn set_uid(&mut self, uid: &str) {
        self.component.set_property(Property::new("UID", uid));
    }

    // -- content ------------------------------------------------------------

    pub fn summary(&self) -> Option<String> {
        self.component.text("SUMMARY")
    }
    pub fn set_summary(&mut self, v: Option<&str>) {
        self.component.set_text("SUMMARY", v);
    }
    pub fn description(&self) -> Option<String> {
        self.component.text("DESCRIPTION")
    }
    pub fn set_description(&mut self, v: Option<&str>) {
        self.component.set_text("DESCRIPTION", v);
    }
    pub fn location(&self) -> Option<String> {
        self.component.text("LOCATION")
    }
    pub fn set_location(&mut self, v: Option<&str>) {
        self.component.set_text("LOCATION", v);
    }

    /// STATUS (`CONFIRMED`, `TENTATIVE`, `CANCELLED`, `NEEDS-ACTION`, `COMPLETED`, …).
    pub fn status(&self) -> Option<String> {
        self.component
            .property("STATUS")
            .map(|p| p.value.to_ascii_uppercase())
    }
    pub fn set_status(&mut self, v: Option<&str>) {
        match v {
            Some(v) => self.component.set_property(Property::new("STATUS", v)),
            None => self.component.remove_properties("STATUS"),
        }
    }

    pub fn categories(&self) -> Vec<String> {
        self.component
            .properties_named("CATEGORIES")
            .flat_map(Property::text_list)
            .filter(|c| !c.is_empty())
            .collect()
    }
    pub fn set_categories(&mut self, cats: &[&str]) {
        self.component.remove_properties("CATEGORIES");
        if !cats.is_empty() {
            let v: Vec<String> = cats.iter().map(|c| crate::ical::escape_text(c)).collect();
            self.component
                .add_property(Property::new("CATEGORIES", v.join(",")));
        }
    }

    /// Events: whether the time shows as busy (TRANSP is not TRANSPARENT).
    pub fn is_busy(&self) -> bool {
        !self
            .component
            .property("TRANSP")
            .is_some_and(|p| p.value.eq_ignore_ascii_case("TRANSPARENT"))
    }

    pub fn sequence(&self) -> u32 {
        self.component
            .property("SEQUENCE")
            .and_then(|p| p.value.trim().parse().ok())
            .unwrap_or(0)
    }

    // -- timing -------------------------------------------------------------

    pub fn start(&self) -> Option<IcalTime> {
        self.time_prop("DTSTART")
    }

    pub fn set_start(&mut self, t: Option<IcalTime>) {
        self.set_time_prop("DTSTART", t);
    }

    /// Whether this is an all-day item (DTSTART, or DUE for undated todos, is a DATE).
    pub fn is_all_day(&self) -> bool {
        self.anchor().is_some_and(|t| t.is_date())
    }

    /// The effective end of an event: DTEND, else DTSTART + DURATION, else (RFC 5545
    /// §3.6.1) one day after an all-day DTSTART or DTSTART itself for timed events.
    /// For todos this is DUE (or DTSTART + DURATION).
    pub fn end(&self) -> Option<IcalTime> {
        let explicit = match self.kind() {
            ItemKind::Event => self.time_prop("DTEND"),
            ItemKind::Todo => self.time_prop("DUE"),
        };
        if explicit.is_some() {
            return explicit;
        }
        let start = self.start()?;
        if let Some(d) = self.duration_prop() {
            return Some(start.add(&d));
        }
        match self.kind() {
            ItemKind::Event if start.is_date() => Some(start.add(&IcalDuration::days(1))),
            ItemKind::Event => Some(start),
            ItemKind::Todo => None,
        }
    }

    /// Set DTEND (events) or DUE (todos), dropping DURATION.
    pub fn set_end(&mut self, t: Option<IcalTime>) {
        self.component.remove_properties("DURATION");
        let name = match self.kind() {
            ItemKind::Event => "DTEND",
            ItemKind::Todo => "DUE",
        };
        self.set_time_prop(name, t);
    }

    /// Todos: DUE.
    pub fn due(&self) -> Option<IcalTime> {
        match self.kind() {
            ItemKind::Todo => self.end(),
            ItemKind::Event => None,
        }
    }

    pub fn set_due(&mut self, t: Option<IcalTime>) {
        if self.kind() == ItemKind::Todo {
            self.set_end(t);
        }
    }

    /// Length of one occurrence, measured in wall-clock days + seconds so that a
    /// 09:00–17:00 series stays 09:00–17:00 across DST changes.
    pub fn occurrence_duration(&self) -> Option<IcalDuration> {
        let start = self.start()?;
        if let Some(d) = self.duration_prop() {
            return Some(d);
        }
        self.end().map(|end| start.duration_until(&end))
    }

    fn duration_prop(&self) -> Option<IcalDuration> {
        self.component
            .property("DURATION")
            .and_then(|p| IcalDuration::parse(&p.value))
    }

    /// The time recurrence is anchored to: DTSTART, or DUE for todos without one.
    pub fn anchor(&self) -> Option<IcalTime> {
        self.start().or_else(|| self.due())
    }

    fn time_prop(&self, name: &str) -> Option<IcalTime> {
        self.component
            .property(name)
            .and_then(|p| IcalTime::from_property(p).ok())
    }

    fn set_time_prop(&mut self, name: &str, t: Option<IcalTime>) {
        match t {
            Some(t) => self.component.set_property(t.to_property(name)),
            None => self.component.remove_properties(name),
        }
    }

    // -- recurrence ---------------------------------------------------------

    pub fn rrule(&self) -> Option<RecurRule> {
        self.component
            .property("RRULE")
            .map(|p| RecurRule::parse(&p.value))
    }

    pub fn set_rrule(&mut self, rule: Option<&RecurRule>) {
        match rule {
            Some(r) => self
                .component
                .set_property(Property::new("RRULE", r.to_string())),
            None => self.component.remove_properties("RRULE"),
        }
    }

    pub fn rdates(&self) -> Vec<IcalTime> {
        self.component
            .properties_named("RDATE")
            .flat_map(IcalTime::list_from_property)
            .collect()
    }

    pub fn exdates(&self) -> Vec<IcalTime> {
        self.component
            .properties_named("EXDATE")
            .flat_map(IcalTime::list_from_property)
            .collect()
    }

    /// Exclude one occurrence. The EXDATE is written in the same form as DTSTART.
    pub fn add_exdate(&mut self, recurrence_id: &IcalTime) {
        let t = self.in_anchor_form(recurrence_id);
        if self
            .exdates()
            .iter()
            .any(|e| e.recurrence_key() == t.recurrence_key())
        {
            return;
        }
        self.component.add_property(t.to_property("EXDATE"));
    }

    /// Keep only the EXDATE / RDATE values for which `keep` returns true.
    pub fn retain_exdates(&mut self, keep: impl FnMut(&IcalTime) -> bool) {
        self.retain_time_list("EXDATE", keep);
    }

    pub fn retain_rdates(&mut self, keep: impl FnMut(&IcalTime) -> bool) {
        self.retain_time_list("RDATE", keep);
    }

    /// Rewrite EXDATE / RDATE values through `f`.
    pub(crate) fn map_exdates(&mut self, f: impl FnMut(&IcalTime) -> IcalTime) {
        self.map_time_list("EXDATE", f);
    }

    pub(crate) fn map_rdates(&mut self, f: impl FnMut(&IcalTime) -> IcalTime) {
        self.map_time_list("RDATE", f);
    }

    fn retain_time_list(&mut self, name: &str, mut keep: impl FnMut(&IcalTime) -> bool) {
        let values: Vec<IcalTime> = self
            .component
            .properties_named(name)
            .flat_map(IcalTime::list_from_property)
            .filter(|t| keep(t))
            .collect();
        self.write_time_list(name, values);
    }

    fn map_time_list(&mut self, name: &str, mut f: impl FnMut(&IcalTime) -> IcalTime) {
        let values: Vec<IcalTime> = self
            .component
            .properties_named(name)
            .flat_map(IcalTime::list_from_property)
            .map(|t| f(&t))
            .collect();
        self.write_time_list(name, values);
    }

    fn write_time_list(&mut self, name: &str, values: Vec<IcalTime>) {
        self.component.remove_properties(name);
        for v in values {
            self.component.add_property(v.to_property(name));
        }
    }

    pub fn recurrence_id(&self) -> Option<IcalTime> {
        self.time_prop("RECURRENCE-ID")
    }

    pub fn set_recurrence_id(&mut self, t: Option<IcalTime>) {
        self.set_time_prop("RECURRENCE-ID", t);
    }

    /// Has RRULE or RDATE.
    pub fn is_recurring(&self) -> bool {
        self.component.property("RRULE").is_some() || self.component.property("RDATE").is_some()
    }

    /// Convert `t` to the form of this item's anchor (same TZID / DATE-ness), so that
    /// EXDATEs and RECURRENCE-IDs match DTSTART as RFC 5545 asks.
    pub fn in_anchor_form(&self, t: &IcalTime) -> IcalTime {
        let Some(a) = self.anchor() else {
            return t.clone();
        };
        match (&a, t) {
            (IcalTime::Date(_), IcalTime::Date(_))
            | (IcalTime::Floating(_), IcalTime::Floating(_))
            | (IcalTime::Utc(_), IcalTime::Utc(_)) => t.clone(),
            (IcalTime::Zoned { tzid: x, .. }, IcalTime::Zoned { tzid: y, .. }) if x == y => {
                t.clone()
            }
            (IcalTime::Date(_), _) => IcalTime::Date(t.date()),
            (_, IcalTime::Date(d)) => a.with_date(*d),
            (_, IcalTime::Floating(n)) => a.with_naive_local(*n),
            _ => a.same_form_at(t.to_utc(Tz::UTC), Tz::UTC),
        }
    }

    // -- todos --------------------------------------------------------------

    pub fn is_completed(&self) -> bool {
        self.status().as_deref() == Some("COMPLETED")
            || self.component.property("COMPLETED").is_some()
    }

    pub fn completed_at(&self) -> Option<DateTime<Utc>> {
        match self.time_prop("COMPLETED")? {
            IcalTime::Utc(u) => Some(u),
            other => Some(other.to_utc(Tz::UTC)),
        }
    }

    /// Mark a todo done (STATUS, COMPLETED, PERCENT-COMPLETE) or reopen it.
    pub fn set_completed(&mut self, done: bool) {
        if done {
            self.set_status(Some("COMPLETED"));
            self.component
                .set_property(IcalTime::Utc(now_secs()).to_property("COMPLETED"));
            self.component
                .set_property(Property::new("PERCENT-COMPLETE", "100"));
        } else {
            self.set_status(Some("NEEDS-ACTION"));
            self.component.remove_properties("COMPLETED");
            self.component.remove_properties("PERCENT-COMPLETE");
        }
    }

    pub fn percent_complete(&self) -> Option<u8> {
        self.component
            .property("PERCENT-COMPLETE")
            .and_then(|p| p.value.trim().parse().ok())
    }

    pub fn set_percent_complete(&mut self, pct: Option<u8>) {
        match pct {
            Some(p) => self
                .component
                .set_property(Property::new("PERCENT-COMPLETE", p.min(100).to_string())),
            None => self.component.remove_properties("PERCENT-COMPLETE"),
        }
    }

    /// 1 (highest) … 9 (lowest); 0 or absent means undefined.
    pub fn priority(&self) -> Option<u8> {
        self.component
            .property("PRIORITY")
            .and_then(|p| p.value.trim().parse().ok())
            .filter(|p| *p > 0)
    }

    pub fn set_priority(&mut self, p: Option<u8>) {
        match p {
            Some(p) => self
                .component
                .set_property(Property::new("PRIORITY", p.min(9).to_string())),
            None => self.component.remove_properties("PRIORITY"),
        }
    }

    // -- bookkeeping --------------------------------------------------------

    /// Record a modification: DTSTAMP and LAST-MODIFIED to now, SEQUENCE + 1.
    pub fn touch(&mut self) {
        let now = IcalTime::Utc(now_secs()).value_string();
        let seq = self.sequence() + 1;
        self.component
            .set_property(Property::new("DTSTAMP", now.clone()));
        self.component
            .set_property(Property::new("LAST-MODIFIED", now));
        self.component
            .set_property(Property::new("SEQUENCE", seq.to_string()));
    }
}

fn now_secs() -> DateTime<Utc> {
    use chrono::Timelike;
    Utc::now().with_nanosecond(0).unwrap_or_else(Utc::now)
}

/// Errors turning iCalendar data into a [`CalendarObject`].
#[derive(Debug, thiserror::Error)]
pub enum ObjectError {
    #[error(transparent)]
    Syntax(#[from] ParseError),
    #[error("no VCALENDAR component")]
    NoCalendar,
    #[error("calendar object contains no VEVENT or VTODO")]
    Empty,
}

/// One calendar object resource: a VCALENDAR with the master item and overrides for
/// a single UID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalendarObject {
    /// VCALENDAR-level properties (PRODID, VERSION, CALSCALE, X-…).
    pub properties: Vec<Property>,
    pub timezones: Vec<Component>,
    /// The master (no RECURRENCE-ID) and overridden occurrences.
    pub items: Vec<Item>,
    /// Anything else (VJOURNAL, VFREEBUSY, …), kept as is.
    pub other: Vec<Component>,
}

impl CalendarObject {
    /// Wrap a single new item.
    pub fn new(item: Item) -> Self {
        Self {
            properties: vec![
                Property::new("VERSION", "2.0"),
                Property::new("PRODID", PRODID),
            ],
            timezones: Vec::new(),
            items: vec![item],
            other: Vec::new(),
        }
    }

    pub fn parse(ics: &str) -> Result<Self, ObjectError> {
        let comps = Component::parse_all(ics)?;
        let cal = comps
            .into_iter()
            .find(|c| c.name == "VCALENDAR")
            .ok_or(ObjectError::NoCalendar)?;
        let mut obj = Self {
            properties: cal.properties,
            timezones: Vec::new(),
            items: Vec::new(),
            other: Vec::new(),
        };
        for c in cal.components {
            if c.name == "VTIMEZONE" {
                obj.timezones.push(c);
            } else if let Some(item) = Item::from_component(c.clone()) {
                obj.items.push(item);
            } else {
                obj.other.push(c);
            }
        }
        if obj.items.is_empty() {
            return Err(ObjectError::Empty);
        }
        Ok(obj)
    }

    pub fn to_ics(&self) -> String {
        let mut cal = Component::new("VCALENDAR");
        cal.properties = self.properties.clone();
        cal.components.extend(self.timezones.iter().cloned());
        cal.components
            .extend(self.items.iter().map(|i| i.component().clone()));
        cal.components.extend(self.other.iter().cloned());
        cal.to_ics()
    }

    pub fn uid(&self) -> Option<&str> {
        self.items.first().and_then(Item::uid)
    }

    pub fn kind(&self) -> ItemKind {
        self.items[0].kind()
    }

    /// The master item (no RECURRENCE-ID). May be absent when only some occurrences of
    /// someone else's series were shared with us.
    pub fn master(&self) -> Option<&Item> {
        self.items.iter().find(|i| i.recurrence_id().is_none())
    }

    pub fn master_mut(&mut self) -> Option<&mut Item> {
        self.items.iter_mut().find(|i| i.recurrence_id().is_none())
    }

    pub fn override_for(&self, recurrence_id: &IcalTime) -> Option<&Item> {
        let key = recurrence_id.recurrence_key();
        self.items
            .iter()
            .find(|i| i.recurrence_id().is_some_and(|r| r.recurrence_key() == key))
    }

    pub(crate) fn override_index(&self, recurrence_id: &IcalTime) -> Option<usize> {
        let key = recurrence_id.recurrence_key();
        self.items
            .iter()
            .position(|i| i.recurrence_id().is_some_and(|r| r.recurrence_key() == key))
    }

    pub fn overrides(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|i| i.recurrence_id().is_some())
    }

    /// Give every item a new UID (used when splitting a series).
    pub fn set_uid(&mut self, uid: &str) {
        for i in &mut self.items {
            i.set_uid(uid);
        }
    }

    /// Make sure every TZID used has a VTIMEZONE (RFC 4791 §4.1), generating missing
    /// ones from the IANA database, and drop VTIMEZONEs nobody references any more.
    pub fn sync_timezones(&mut self) {
        let mut used: BTreeSet<String> = BTreeSet::new();
        let mut years: Option<(i32, i32)> = None;
        for item in &self.items {
            for p in &item.component().properties {
                if let Some(tzid) = p.param("TZID") {
                    used.insert(tzid.to_string());
                    if let Ok(t) = IcalTime::from_property(p) {
                        let y = t.date().year();
                        years = Some(match years {
                            Some((a, b)) => (a.min(y), b.max(y)),
                            None => (y, y),
                        });
                    }
                }
            }
        }
        self.timezones.retain(|tz| {
            tz.property("TZID")
                .is_some_and(|p| used.contains(p.value.as_str()))
        });
        let (first, last) = years.unwrap_or((2000, 2000));
        for tzid in used {
            let present = self
                .timezones
                .iter()
                .any(|t| t.property("TZID").is_some_and(|p| p.value == tzid));
            if present {
                continue;
            }
            if let Some(tz) = resolve_tzid(&tzid) {
                // Cover the item's dates plus a decade of recurrences after them.
                let from = NaiveDate::from_ymd_opt(first - 1, 1, 1).unwrap();
                let to = NaiveDate::from_ymd_opt(last + 10, 1, 1).unwrap();
                let mut vtz = vtimezone(tz, from, to);
                vtz.set_property(Property::new("TZID", tzid.clone()));
                self.timezones.push(vtz);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDateTime;

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    #[test]
    fn all_day_event_has_exclusive_end() {
        let d = |m, day| NaiveDate::from_ymd_opt(2026, m, day).unwrap();
        let ev = Item::new_all_day_event("Holiday", d(7, 1), d(7, 3));
        assert!(ev.is_all_day());
        assert_eq!(ev.end(), Some(IcalTime::Date(d(7, 4))));
        let ics = CalendarObject::new(ev).to_ics();
        assert!(ics.contains("DTSTART;VALUE=DATE:20260701"));
        assert!(ics.contains("DTEND;VALUE=DATE:20260704"));
    }

    #[test]
    fn implicit_ends() {
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:1\r\nDTSTART;VALUE=DATE:20260101\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let obj = CalendarObject::parse(ics).unwrap();
        assert_eq!(
            obj.items[0].end(),
            Some(IcalTime::Date(NaiveDate::from_ymd_opt(2026, 1, 2).unwrap()))
        );
        let ics = ics.replace(
            "DTSTART;VALUE=DATE:20260101",
            "DTSTART:20260101T100000Z\r\nDURATION:PT90M",
        );
        let obj = CalendarObject::parse(&ics).unwrap();
        assert_eq!(
            obj.items[0].end().unwrap().value_string(),
            "20260101T113000Z"
        );
    }

    #[test]
    fn todo_completion() {
        let mut t = Item::new_todo("Buy milk");
        assert_eq!(t.status().as_deref(), Some("NEEDS-ACTION"));
        t.set_due(Some(IcalTime::Date(
            NaiveDate::from_ymd_opt(2026, 1, 2).unwrap(),
        )));
        t.set_priority(Some(1));
        t.set_completed(true);
        assert!(t.is_completed());
        assert!(t.completed_at().is_some());
        assert_eq!(t.percent_complete(), Some(100));
        t.set_completed(false);
        assert!(!t.is_completed());
        assert_eq!(t.priority(), Some(1));
        assert!(t.end().is_some());
    }

    #[test]
    fn exdate_follows_dtstart_form() {
        let mut ev = Item::new_event(
            "Standup",
            IcalTime::zoned(dt("2026-01-05 09:00"), Tz::Europe__Berlin),
            IcalTime::zoned(dt("2026-01-05 09:15"), Tz::Europe__Berlin),
        );
        ev.set_rrule(Some(&RecurRule::new("DAILY")));
        // An occurrence id given in UTC is stored as a Berlin-local EXDATE.
        let utc = IcalTime::Utc(dt("2026-01-07 08:00").and_utc());
        ev.add_exdate(&utc);
        ev.add_exdate(&utc);
        let ex = ev.exdates();
        assert_eq!(ex.len(), 1);
        assert_eq!(
            ex[0],
            IcalTime::zoned(dt("2026-01-07 09:00"), Tz::Europe__Berlin)
        );
    }

    #[test]
    fn keeps_unknown_properties_through_edits() {
        let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:other\r\nBEGIN:VEVENT\r\nUID:1\r\nDTSTART:20260101T100000Z\r\nSUMMARY:a\r\nX-OTHER-CLIENT:keep\r\nATTENDEE;CN=Bob:mailto:bob@example.com\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT5M\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let mut obj = CalendarObject::parse(ics).unwrap();
        obj.items[0].set_summary(Some("b"));
        obj.items[0].touch();
        let out = obj.to_ics();
        assert!(out.contains("X-OTHER-CLIENT:keep"));
        assert!(out.contains("ATTENDEE;CN=Bob:mailto:bob@example.com"));
        assert!(out.contains("BEGIN:VALARM"));
        assert!(out.contains("SEQUENCE:1"));
        assert!(out.contains("SUMMARY:b"));
    }

    #[test]
    fn sync_timezones_adds_and_prunes() {
        let ev = Item::new_event(
            "x",
            IcalTime::zoned(dt("2026-01-05 09:00"), Tz::America__New_York),
            IcalTime::zoned(dt("2026-01-05 10:00"), Tz::America__New_York),
        );
        let mut obj = CalendarObject::new(ev);
        let mut stale = Component::new("VTIMEZONE");
        stale.add_property(Property::new("TZID", "Europe/Paris"));
        obj.timezones.push(stale);
        obj.sync_timezones();
        assert_eq!(obj.timezones.len(), 1);
        assert_eq!(
            obj.timezones[0].property("TZID").unwrap().value,
            "America/New_York"
        );
    }
}
