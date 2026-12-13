//! The events the window shows: calendars, and one `CalendarObject` per resource, kept
//! on disk as `.ics` files. Grids draw [`Instance`]s, never the stored objects.
//!
//! Layout on disk (under the data directory):
//! ```text
//! calendars.json                    [{ id, name, color, visible }]
//! events/<calendar id>/<entry id>.ics
//! ```

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{NaiveDate, NaiveDateTime};
use chrono_tz::Tz;
use icedcal_core::ical::localize;
use icedcal_core::{CalendarObject, EditOutcome, EditScope, IcalTime, Item};
use serde::{Deserialize, Serialize};

use crate::dates::{add_days, start_of_day};
use crate::rules::Rule;
use crate::theme::CalColor;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Calendar {
    pub id: String,
    pub name: String,
    #[serde(with = "color_name")]
    pub color: CalColor,
    #[serde(default = "yes")]
    pub visible: bool,
}

fn yes() -> bool {
    true
}

mod color_name {
    use super::CalColor;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(c: &CalColor, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(super::color_label(*c))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<CalColor, D::Error> {
        let name = String::deserialize(d)?;
        Ok(match name.as_str() {
            "red" => CalColor::Red,
            "yellow" => CalColor::Yellow,
            "green" => CalColor::Green,
            "blue" => CalColor::Blue,
            "purple" => CalColor::Purple,
            _ => CalColor::Grey,
        })
    }
}

pub fn color_label(c: CalColor) -> &'static str {
    match c {
        CalColor::Red => "red",
        CalColor::Yellow => "yellow",
        CalColor::Green => "green",
        CalColor::Blue => "blue",
        CalColor::Purple => "purple",
        CalColor::Grey => "grey",
    }
}

/// One stored resource: a series (master + overrides) or a one-time event.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: String,
    pub calendar: String,
    pub obj: CalendarObject,
}

/// An occurrence's identity: the resource, plus the original start for a series.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct InstanceId {
    pub entry: String,
    pub rid: Option<i64>,
}

/// One occurrence as the grids draw it, in the viewer's wall-clock time.
#[derive(Clone, Debug)]
pub struct Instance {
    pub id: InstanceId,
    pub rid: Option<IcalTime>,
    pub calendar: String,
    pub color: CalColor,
    pub title: String,
    pub location: String,
    pub description: String,
    pub start: NaiveDateTime,
    /// Exclusive. For an all-day event, 00:00 after its last day.
    pub end: NaiveDateTime,
    pub all_day: bool,
    pub recurring: bool,
    /// This occurrence was changed on its own.
    pub changed: bool,
    /// The series' rule in words, for the popover.
    pub rule_text: Option<String>,
}

impl Instance {
    /// Whether the event is drawn as a bar (all-day strip, month bars) rather than in
    /// the hours: all-day events and timed ones of 24 hours or longer.
    pub fn is_bar(&self) -> bool {
        self.all_day || (self.end - self.start).num_minutes() >= 24 * 60
    }

    /// The last calendar day the event touches.
    pub fn last_day(&self) -> NaiveDate {
        if self.all_day || (self.end > self.start && self.end.time() == chrono::NaiveTime::MIN)
        {
            add_days(self.end.date(), -1).max(self.start.date())
        } else {
            self.end.date()
        }
    }
}

/// The whole local state that undo steps through.
#[derive(Clone, Debug, Default)]
pub struct Store {
    pub calendars: Vec<Calendar>,
    pub entries: Vec<Entry>,
    dir: Option<PathBuf>,
}

/// Wall-clock time of a stored value, as seen in `tz`.
pub fn local_of(t: &IcalTime, tz: Tz) -> NaiveDateTime {
    match t {
        IcalTime::Date(d) => start_of_day(*d),
        IcalTime::Floating(n) => *n,
        other => other.to_utc(tz).with_timezone(&tz).naive_local(),
    }
}

/// A wall-clock time from the window as a stored value: a DATE for all-day events,
/// otherwise the same form as `like` (keeping its zone), or zoned in `tz` if new.
pub fn ical_of(local: NaiveDateTime, all_day: bool, like: Option<&IcalTime>, tz: Tz) -> IcalTime {
    if all_day {
        return IcalTime::Date(local.date());
    }
    match like {
        Some(t) if !t.is_date() => t.same_form_at(localize(tz, local), tz),
        _ => IcalTime::zoned(local, tz),
    }
}

impl Store {
    /// The store kept in `dir`, created with a starter calendar on first run.
    pub fn open(dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(dir.join("events"))?;
        let cal_file = dir.join("calendars.json");
        let calendars: Vec<Calendar> = match fs::read_to_string(&cal_file) {
            Ok(s) => serde_json::from_str(&s).map_err(io::Error::other)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => vec![
                Calendar {
                    id: "personal".into(),
                    name: "Personal".into(),
                    color: CalColor::Green,
                    visible: true,
                },
                Calendar {
                    id: "work".into(),
                    name: "Work".into(),
                    color: CalColor::Blue,
                    visible: true,
                },
            ],
            Err(e) => return Err(e),
        };
        let mut entries = Vec::new();
        for cal in &calendars {
            let cdir = dir.join("events").join(&cal.id);
            let Ok(read) = fs::read_dir(&cdir) else {
                continue;
            };
            for f in read.flatten() {
                let path = f.path();
                if path.extension().is_none_or(|e| e != "ics") {
                    continue;
                }
                let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                match fs::read_to_string(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|s| CalendarObject::parse(&s).map_err(|e| e.to_string()))
                {
                    Ok(obj) => entries.push(Entry {
                        id: id.to_string(),
                        calendar: cal.id.clone(),
                        obj,
                    }),
                    Err(e) => eprintln!("icedcal: skipping {}: {e}", path.display()),
                }
            }
        }
        let store = Store {
            calendars,
            entries,
            dir: Some(dir.to_path_buf()),
        };
        store.save_calendars()?;
        Ok(store)
    }

    /// A store that lives in memory only.
    pub fn in_memory(calendars: Vec<Calendar>, entries: Vec<Entry>) -> Self {
        Store {
            calendars,
            entries,
            dir: None,
        }
    }

    pub fn calendar(&self, id: &str) -> Option<&Calendar> {
        self.calendars.iter().find(|c| c.id == id)
    }

    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// Every occurrence of a visible calendar overlapping the days `[from, to)`,
    /// sorted by start.
    pub fn instances(&self, from: NaiveDate, to: NaiveDate, tz: Tz) -> Vec<Instance> {
        let visible: HashMap<&str, &Calendar> = self
            .calendars
            .iter()
            .filter(|c| c.visible)
            .map(|c| (c.id.as_str(), c))
            .collect();
        let mut out = Vec::new();
        for e in &self.entries {
            if let Some(cal) = visible.get(e.calendar.as_str()) {
                out.extend(entry_instances(e, cal.color, from, to, tz));
            }
        }
        out.sort_by(|a, b| a.start.cmp(&b.start).then(b.end.cmp(&a.end)));
        out
    }

    // -- changes ----------------------------------------------------------------------

    pub fn add(&mut self, calendar: &str, obj: CalendarObject) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        self.entries.push(Entry {
            id: id.clone(),
            calendar: calendar.to_string(),
            obj,
        });
        self.persist(&id);
        id
    }

    /// Write back what an edit or delete produced. A created half of a split series
    /// goes to `created_calendar`.
    pub fn apply(&mut self, entry: &str, outcome: EditOutcome, created_calendar: Option<&str>) {
        let calendar = self
            .entry(entry)
            .map(|e| e.calendar.clone())
            .unwrap_or_default();
        match outcome.updated {
            Some(obj) => {
                if let Some(e) = self.entries.iter_mut().find(|e| e.id == entry) {
                    e.obj = obj;
                }
                self.persist(entry);
            }
            None => self.remove(entry),
        }
        if let Some(obj) = outcome.created {
            self.add(created_calendar.unwrap_or(&calendar), obj);
        }
    }

    pub fn remove(&mut self, entry: &str) {
        if let Some(pos) = self.entries.iter().position(|e| e.id == entry) {
            let e = self.entries.remove(pos);
            if let Some(path) = self.path_of(&e) {
                let _ = fs::remove_file(path);
            }
        }
    }

    /// Move a whole resource to another calendar.
    pub fn move_to(&mut self, entry: &str, calendar: &str) {
        let Some(e) = self.entries.iter_mut().find(|e| e.id == entry) else {
            return;
        };
        if e.calendar == calendar {
            return;
        }
        let old = e.clone();
        e.calendar = calendar.to_string();
        if let Some(path) = self.path_of(&old) {
            let _ = fs::remove_file(path);
        }
        self.persist(entry);
    }

    /// Put the entries back as they were in `snapshot` (undo), writing only what differs.
    pub fn restore(&mut self, snapshot: Vec<Entry>) {
        let before: HashMap<String, Entry> = self
            .entries
            .drain(..)
            .map(|e| (e.id.clone(), e))
            .collect();
        self.entries = snapshot;
        for (id, old) in &before {
            match self.entry(id) {
                Some(now) if now == old => {}
                Some(now) if now.calendar == old.calendar => self.persist(id),
                _ => {
                    if let Some(p) = self.path_of(old) {
                        let _ = fs::remove_file(p);
                    }
                    if self.entry(id).is_some() {
                        self.persist(id);
                    }
                }
            }
        }
        let new_ids: Vec<String> = self
            .entries
            .iter()
            .filter(|e| !before.contains_key(&e.id))
            .map(|e| e.id.clone())
            .collect();
        for id in new_ids {
            self.persist(&id);
        }
    }

    pub fn set_visible(&mut self, calendar: &str, visible: bool) {
        if let Some(c) = self.calendars.iter_mut().find(|c| c.id == calendar) {
            c.visible = visible;
        }
        if let Err(e) = self.save_calendars() {
            eprintln!("icedcal: could not save calendars: {e}");
        }
    }

    // -- disk -------------------------------------------------------------------------

    fn path_of(&self, e: &Entry) -> Option<PathBuf> {
        Some(
            self.dir
                .as_ref()?
                .join("events")
                .join(&e.calendar)
                .join(format!("{}.ics", e.id)),
        )
    }

    fn persist(&self, entry: &str) {
        let Some(e) = self.entry(entry) else {
            return;
        };
        let Some(path) = self.path_of(e) else {
            return;
        };
        let write = || -> io::Result<()> {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            let tmp = path.with_extension("ics.tmp");
            fs::write(&tmp, e.obj.to_ics())?;
            fs::rename(&tmp, &path)
        };
        if let Err(err) = write() {
            eprintln!("icedcal: could not save {}: {err}", path.display());
        }
    }

    fn save_calendars(&self) -> io::Result<()> {
        let Some(dir) = &self.dir else {
            return Ok(());
        };
        let json = serde_json::to_string_pretty(&self.calendars).map_err(io::Error::other)?;
        fs::write(dir.join("calendars.json"), json)
    }
}

fn entry_instances(
    e: &Entry,
    color: CalColor,
    from: NaiveDate,
    to: NaiveDate,
    tz: Tz,
) -> Vec<Instance> {
    let (Some(from_utc), Some(to_utc)) = (
        Some(localize(tz, start_of_day(from))),
        Some(localize(tz, start_of_day(to))),
    ) else {
        return Vec::new();
    };
    let master = e.obj.master();
    let recurring = master.is_some_and(Item::is_recurring);
    let rule_text = master.filter(|_| recurring).map(|m| {
        let start = m.start().map(|s| local_of(&s, tz).date()).unwrap_or(from);
        m.rrule()
            .and_then(|r| Rule::from_rrule(&r, start, tz))
            .map(|r| r.describe(start))
            .unwrap_or_else(|| "Repeats".to_string())
    });
    let occs = match e.obj.occurrences(from_utc, to_utc, tz) {
        Ok(o) => o,
        Err(err) => {
            eprintln!("icedcal: cannot expand {}: {err}", e.id);
            return Vec::new();
        }
    };
    occs.into_iter()
        .filter_map(|o| {
            let item = &e.obj.items[o.item_index];
            if item.kind() != icedcal_core::ItemKind::Event {
                return None;
            }
            let start_t = o.start.as_ref()?;
            let all_day = start_t.is_date();
            let start = local_of(start_t, tz);
            let end = o
                .end
                .as_ref()
                .map(|t| local_of(t, tz))
                .unwrap_or(if all_day {
                    start_of_day(add_days(start.date(), 1))
                } else {
                    start
                })
                .max(start);
            Some(Instance {
                id: InstanceId {
                    entry: e.id.clone(),
                    rid: o.recurrence_id.as_ref().map(IcalTime::recurrence_key),
                },
                rid: o.recurrence_id.clone(),
                calendar: e.calendar.clone(),
                color,
                title: item.summary().unwrap_or_default(),
                location: item.location().unwrap_or_default(),
                description: item.description().unwrap_or_default(),
                start,
                end,
                all_day,
                recurring,
                changed: o.is_override,
                rule_text: rule_text.clone(),
            })
        })
        .collect()
}

/// What an edit asks for, from the editor or from a drag.
#[derive(Clone, Debug)]
pub struct Change {
    pub title: Option<String>,
    pub start: Option<NaiveDateTime>,
    pub end: Option<NaiveDateTime>,
    pub all_day: Option<bool>,
    pub location: Option<String>,
    pub description: Option<String>,
    /// `Some(None)` removes the rule; `None` leaves it alone.
    pub rule: Option<Option<Rule>>,
}

impl Change {
    pub fn times(start: NaiveDateTime, end: NaiveDateTime) -> Self {
        Change {
            title: None,
            start: Some(start),
            end: Some(end),
            all_day: None,
            location: None,
            description: None,
            rule: None,
        }
    }

    /// Apply to an item (the occurrence as the editor sees it).
    pub fn apply_to(&self, item: &mut Item, tz: Tz) {
        let opt = |s: &String| if s.trim().is_empty() { None } else { Some(s.clone()) };
        if let Some(t) = &self.title {
            item.set_summary(opt(t).as_deref());
        }
        if let Some(l) = &self.location {
            item.set_location(opt(l).as_deref());
        }
        if let Some(d) = &self.description {
            item.set_description(opt(d).as_deref());
        }
        let all_day = self.all_day.unwrap_or_else(|| item.is_all_day());
        let old_start = item.start();
        let old_end = item.end();
        if let Some(s) = self.start {
            item.set_start(Some(ical_of(s, all_day, old_start.as_ref(), tz)));
        }
        if let Some(e) = self.end {
            item.set_end(Some(ical_of(e, all_day, old_end.as_ref().or(old_start.as_ref()), tz)));
        }
        if let Some(rule) = &self.rule {
            match (rule, item.start()) {
                (Some(r), Some(dtstart)) => item.set_rrule(Some(&r.to_rrule(&dtstart, tz))),
                _ => item.set_rrule(None),
            }
        }
    }
}

/// A new one-time or repeating event.
pub fn new_object(
    title: &str,
    start: NaiveDateTime,
    end: NaiveDateTime,
    all_day: bool,
    location: &str,
    description: &str,
    rule: Option<&Rule>,
    tz: Tz,
) -> CalendarObject {
    let mut item = if all_day {
        Item::new_all_day_event(title, start.date(), add_days(end.date(), -1).max(start.date()))
    } else {
        Item::new_event(title, IcalTime::zoned(start, tz), IcalTime::zoned(end, tz))
    };
    if title.trim().is_empty() {
        item.set_summary(None);
    }
    if !location.trim().is_empty() {
        item.set_location(Some(location));
    }
    if !description.trim().is_empty() {
        item.set_description(Some(description));
    }
    if let (Some(r), Some(dtstart)) = (rule, item.start()) {
        item.set_rrule(Some(&r.to_rrule(&dtstart, tz)));
    }
    let mut obj = CalendarObject::new(item);
    obj.sync_timezones();
    obj
}

/// The scope to use for a change to a one-time event.
pub const WHOLE: EditScope = EditScope::AllOccurrences;

#[cfg(test)]
mod tests {
    use super::*;

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    /// Adding, undoing and reopening all agree with what is on disk.
    #[test]
    fn survives_reopening() {
        let dir = std::env::temp_dir().join(format!("icedcal-store-{}", uuid::Uuid::new_v4()));
        let tz: Tz = "Europe/Berlin".parse().unwrap();
        let day = dt("2026-12-14 00:00").date();
        let count = |s: &Store| s.instances(day, crate::dates::add_days(day, 1), tz).len();

        let mut store = Store::open(&dir).unwrap();
        assert_eq!(store.calendars.len(), 2);
        let before = store.entries.clone();
        let obj = new_object("Dentist", dt("2026-12-14 16:00"), dt("2026-12-14 16:45"), false, "", "", None, tz);
        store.add("personal", obj);
        let lunch = new_object("Lunch", dt("2026-12-14 12:00"), dt("2026-12-14 13:00"), false, "", "", None, tz);
        store.add("work", lunch);
        assert_eq!(count(&store), 2);

        let reopened = Store::open(&dir).unwrap();
        let mut titles: Vec<String> = reopened.instances(day, crate::dates::add_days(day, 1), tz).into_iter().map(|i| i.title).collect();
        titles.sort();
        assert_eq!(titles, ["Dentist", "Lunch"]);

        store.restore(before);
        assert_eq!(count(&store), 0);
        assert_eq!(count(&Store::open(&dir).unwrap()), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
