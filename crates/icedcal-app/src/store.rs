//! The events and tasks the window shows: calendars, and one `CalendarObject` per
//! resource, kept on disk as `.ics` files. Grids and the task list draw [`Instance`]s,
//! never the stored objects.
//!
//! Layout on disk (under the data directory):
//! ```text
//! calendars.json                    [{ id, name, color, visible, account?, href?, … }]
//! sync.json                         what accounts still have to upload, ETags, sync tokens
//! events/<calendar id>/<entry id>.ics
//! ```

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use chrono_tz::Tz;
use icedcal_core::ical::localize;
use icedcal_core::{
    Alarm, CalendarObject, EditOutcome, EditScope, IcalTime, Item, ItemKind, Occurrence, TodoStatus,
};
use serde::{Deserialize, Serialize};

use crate::colors::Tint;
use crate::dates::{add_days, start_of_day};
use crate::rules::Rule;
use crate::theme::CalColor;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Calendar {
    pub id: String,
    pub name: String,
    pub color: Tint,
    #[serde(default = "yes")]
    pub visible: bool,
    /// The account it syncs with; none for a calendar on this computer only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// Its address on the account's server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub read_only: bool,
    /// The colour was picked here, so the server's does not replace it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub color_pinned: bool,
    /// The picked colour has not reached the server yet.
    #[serde(default, skip_serializing_if = "is_false")]
    pub color_unsent: bool,
    /// Renamed here, and the server does not have the new name yet.
    #[serde(default, skip_serializing_if = "is_false")]
    pub name_unsent: bool,
    /// Takes events. A server's task list does not.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub events: bool,
    /// Takes tasks. Some servers keep events and tasks in separate calendars.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub todos: bool,
}

fn is_false(b: &bool) -> bool {
    !b
}

fn is_true(b: &bool) -> bool {
    *b
}

impl Calendar {
    pub fn local(id: &str, name: &str, color: Tint) -> Self {
        Calendar {
            id: id.into(),
            name: name.into(),
            color,
            visible: true,
            account: None,
            href: None,
            read_only: false,
            color_pinned: false,
            color_unsent: false,
            name_unsent: false,
            events: true,
            todos: true,
        }
    }

    /// Whether it takes items of this kind.
    pub fn takes(&self, kind: ItemKind) -> bool {
        match kind {
            ItemKind::Event => self.events,
            ItemKind::Todo => self.todos,
        }
    }
}

/// What the server says about one of an account's calendars.
#[derive(Clone, Debug)]
pub struct ServerCalendar {
    pub href: String,
    pub name: String,
    pub color: Option<String>,
    pub read_only: bool,
    pub events: bool,
    pub todos: bool,
}

/// Where an entry lives on its server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Remote {
    pub href: String,
    pub etag: Option<String>,
}

/// An entry deleted (or moved away) here, still to be deleted on its server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tombstone {
    pub entry: String,
    pub account: String,
    pub calendar: String,
    pub href: String,
    pub etag: Option<String>,
}

/// What a sync remembers about one calendar between runs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalState {
    pub sync_token: Option<String>,
    pub ctag: Option<String>,
    pub etags: HashMap<String, String>,
}

/// Everything about accounts that is not an event: kept in `sync.json`, and never part
/// of undo, so undoing an edit cannot bring back an old ETag.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct SyncBook {
    states: HashMap<String, CalState>,
    remote: HashMap<String, Remote>,
    dirty: BTreeSet<String>,
    tombstones: Vec<Tombstone>,
}

fn yes() -> bool {
    true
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
    pub color: Tint,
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
    /// The occurrence's alarms (its override's, or the series').
    pub alarms: Vec<Alarm>,
    /// Set for a task (VTODO), whose `start` and `end` are both its due time, or its
    /// start if it has no due date (midnight for dates). See [`Task`].
    pub task: Option<Task>,
}

/// What a task has beyond an occurrence.
#[derive(Clone, Debug, PartialEq)]
pub struct Task {
    /// Wall-clock due time; midnight for a due date. `None` for a task without one.
    pub due: Option<NaiveDateTime>,
    pub status: TodoStatus,
    /// When it was ticked off.
    pub completed: Option<NaiveDateTime>,
    /// 1 (highest) to 9 (lowest).
    pub priority: Option<u8>,
}

impl Task {
    pub fn is_done(&self) -> bool {
        self.status.is_closed()
    }

    /// Due before `now`: a due date before today, or a due time already past.
    pub fn is_overdue(&self, all_day: bool, now: NaiveDateTime) -> bool {
        !self.is_done()
            && self.due.is_some_and(|d| {
                if all_day {
                    d.date() < now.date()
                } else {
                    d < now
                }
            })
    }
}

impl Instance {
    /// Whether the event is drawn as a bar (all-day strip, month bars) rather than in
    /// the hours: all-day events and timed ones of 24 hours or longer.
    pub fn is_bar(&self) -> bool {
        self.all_day || (self.end - self.start).num_minutes() >= 24 * 60
    }

    /// The last calendar day the event touches.
    pub fn last_day(&self) -> NaiveDate {
        if self.all_day || (self.end > self.start && self.end.time() == chrono::NaiveTime::MIN) {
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
    book: SyncBook,
    journal: Option<Vec<(String, Option<Entry>)>>,
    revs: HashMap<String, u64>,
    next_rev: u64,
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
    /// The store kept in `dir`, created with two starter calendars on first run.
    pub fn open(dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(dir.join("events"))?;
        let calendars: Vec<Calendar> = match fs::read_to_string(dir.join("calendars.json")) {
            Ok(s) => serde_json::from_str(&s).map_err(io::Error::other)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => vec![
                Calendar::local("personal", "Personal", Tint::Named(CalColor::Green)),
                Calendar::local("work", "Work", Tint::Named(CalColor::Blue)),
            ],
            Err(e) => return Err(e),
        };
        let book: SyncBook = match fs::read_to_string(dir.join("sync.json")) {
            Ok(s) => serde_json::from_str(&s).map_err(io::Error::other)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => SyncBook::default(),
            Err(e) => return Err(e),
        };
        let mut entries = Vec::new();
        for cal in &calendars {
            let Ok(read) = fs::read_dir(dir.join("events").join(&cal.id)) else {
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
            book,
            ..Store::default()
        };
        store.save_calendars();
        Ok(store)
    }

    /// A store that lives in memory only.
    pub fn in_memory(calendars: Vec<Calendar>, entries: Vec<Entry>) -> Self {
        Store {
            calendars,
            entries,
            ..Store::default()
        }
    }

    pub fn calendar(&self, id: &str) -> Option<&Calendar> {
        self.calendars.iter().find(|c| c.id == id)
    }

    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    fn account_of(&self, calendar: &str) -> Option<&str> {
        self.calendar(calendar).and_then(|c| c.account.as_deref())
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

    /// The tasks of visible calendars: for each, the occurrence still to do (for a
    /// repeating one, see [`CalendarObject::current_todo`]), and what was ticked off.
    pub fn tasks(&self, now: DateTime<Utc>, tz: Tz) -> Vec<Instance> {
        let mut out = Vec::new();
        for e in &self.entries {
            let Some(cal) = self.calendar(&e.calendar).filter(|c| c.visible) else {
                continue;
            };
            if e.obj.kind() != ItemKind::Todo {
                continue;
            }
            let current = match e.obj.current_todo(now, tz) {
                Ok(c) => c,
                Err(err) => {
                    eprintln!("icedcal: cannot expand {}: {err}", e.id);
                    None
                }
            };
            for o in current.into_iter().chain(e.obj.closed_todos()) {
                out.push(task_instance(e, cal.color, &o, tz));
            }
        }
        out
    }

    // -- changes from the window --------------------------------------------------------
    //
    // Everything the person does goes through `set_entry`, which writes the file, notes
    // what an account has to upload, and records the old state for undo.

    /// Start recording changes, for one undo step.
    pub fn begin(&mut self) {
        self.journal = Some(Vec::new());
    }

    /// Stop recording: what changed, with each entry's state before.
    pub fn end(&mut self) -> Vec<(String, Option<Entry>)> {
        self.journal.take().unwrap_or_default()
    }

    /// Put entries back as they were (undo), newest change first. An entry whose
    /// calendar has been deleted since stays as it is.
    pub fn revert(&mut self, changes: Vec<(String, Option<Entry>)>) {
        for (id, old) in changes.into_iter().rev() {
            if old
                .as_ref()
                .is_some_and(|e| self.calendar(&e.calendar).is_none())
            {
                continue;
            }
            self.set_entry(&id, old);
        }
    }

    pub fn add(&mut self, calendar: &str, obj: CalendarObject) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        self.set_entry(
            &id,
            Some(Entry {
                id: id.clone(),
                calendar: calendar.to_string(),
                obj,
            }),
        );
        id
    }

    /// Write back what an edit or delete produced. A created half of a split series
    /// goes to `created_calendar`.
    pub fn apply(&mut self, entry: &str, outcome: EditOutcome, created_calendar: Option<&str>) {
        let calendar = self
            .entry(entry)
            .map(|e| e.calendar.clone())
            .unwrap_or_default();
        let new = outcome.updated.map(|obj| Entry {
            id: entry.to_string(),
            calendar: calendar.clone(),
            obj,
        });
        self.set_entry(entry, new);
        if let Some(obj) = outcome.created {
            self.add(created_calendar.unwrap_or(&calendar), obj);
        }
    }

    #[cfg(test)]
    pub fn remove(&mut self, entry: &str) {
        self.set_entry(entry, None);
    }

    /// Move a whole resource to another calendar.
    pub fn move_to(&mut self, entry: &str, calendar: &str) {
        if let Some(mut e) = self.entry(entry).cloned()
            && e.calendar != calendar
        {
            e.calendar = calendar.to_string();
            self.set_entry(entry, Some(e));
        }
    }

    /// Accounts with changes waiting to go up.
    pub fn accounts_to_push(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .book
            .dirty
            .iter()
            .filter_map(|id| self.entry(id))
            .filter_map(|e| self.account_of(&e.calendar))
            .chain(self.book.tombstones.iter().map(|t| t.account.as_str()))
            .map(str::to_string)
            .collect();
        out.sort();
        out.dedup();
        out
    }

    fn set_entry(&mut self, id: &str, new: Option<Entry>) {
        let pos = self.entries.iter().position(|e| e.id == id);
        let old = pos.map(|i| self.entries[i].clone());
        if old == new {
            return;
        }
        if let Some(j) = &mut self.journal
            && !j.iter().any(|(k, _)| k == id)
        {
            j.push((id.to_string(), old.clone()));
        }

        // Upload bookkeeping, for calendars that belong to an account.
        let same_cal = matches!((&old, &new), (Some(o), Some(n)) if o.calendar == n.calendar);
        if !same_cal && let Some(o) = &old {
            if let (Some(account), Some(r)) = (
                self.account_of(&o.calendar).map(str::to_string),
                self.book.remote.remove(id),
            ) {
                self.book.tombstones.push(Tombstone {
                    entry: id.to_string(),
                    account,
                    calendar: o.calendar.clone(),
                    href: r.href,
                    etag: r.etag,
                });
            }
            self.book.dirty.remove(id);
        }
        if let Some(n) = &new
            && let Some(account) = self.account_of(&n.calendar).map(str::to_string)
        {
            // Undoing a delete that has not gone up yet: the server copy is still
            // there, so update it rather than creating another.
            if !self.book.remote.contains_key(id)
                && let Some(i) =
                    self.book.tombstones.iter().position(|t| {
                        t.entry == id && t.calendar == n.calendar && t.account == account
                    })
            {
                let t = self.book.tombstones.remove(i);
                self.book.remote.insert(
                    id.to_string(),
                    Remote {
                        href: t.href,
                        etag: t.etag,
                    },
                );
            }
            self.book.dirty.insert(id.to_string());
        }

        if let Some(o) = &old
            && new.as_ref().is_none_or(|n| n.calendar != o.calendar)
        {
            self.delete_file(o);
        }
        match (pos, new) {
            (Some(i), Some(n)) => self.entries[i] = n,
            (Some(i), None) => {
                self.entries.remove(i);
            }
            (None, Some(n)) => self.entries.push(n),
            (None, None) => {}
        }
        if self.entry(id).is_some() {
            self.persist(id);
        }
        self.bump(id);
        self.save_book();
    }

    fn bump(&mut self, id: &str) {
        self.next_rev += 1;
        self.revs.insert(id.to_string(), self.next_rev);
    }

    /// Changes whenever any entry does.
    pub fn version(&self) -> u64 {
        self.next_rev
    }

    /// Changes each time the entry does; a sync uses it to tell whether an upload is
    /// still current.
    pub fn rev(&self, id: &str) -> u64 {
        self.revs.get(id).copied().unwrap_or(0)
    }

    // -- calendars ----------------------------------------------------------------------

    pub fn set_visible(&mut self, calendar: &str, visible: bool) {
        if let Some(c) = self.calendars.iter_mut().find(|c| c.id == calendar) {
            c.visible = visible;
        }
        self.save_calendars();
    }

    /// A colour the person picked. For an account's calendar it is kept over the
    /// server's from now on.
    pub fn set_color(&mut self, calendar: &str, color: Tint) {
        if let Some(c) = self.calendars.iter_mut().find(|c| c.id == calendar) {
            c.color = color;
            c.color_pinned = c.account.is_some();
            // The server will not take it for a read-only calendar; it stays here.
            c.color_unsent = c.account.is_some() && !c.read_only;
        }
        self.save_calendars();
    }

    /// A new calendar, empty. Its id must be new.
    pub fn add_calendar(&mut self, cal: Calendar) {
        if self.calendar(&cal.id).is_none() {
            self.calendars.push(cal);
            self.save_calendars();
        }
    }

    /// A name the person gave. An account's calendar sends it to the server.
    pub fn rename_calendar(&mut self, calendar: &str, name: &str) {
        if let Some(c) = self.calendars.iter_mut().find(|c| c.id == calendar)
            && c.name != name
        {
            c.name = name.to_string();
            c.name_unsent = c.account.is_some() && !c.read_only;
        }
        self.save_calendars();
    }

    /// The server has what a sync sent: the colour, and the name if it is still the
    /// one sent (it may have been changed again meanwhile).
    pub fn patch_sent(&mut self, calendar: &str, name: Option<&str>, color: bool) {
        if let Some(c) = self.calendars.iter_mut().find(|c| c.id == calendar) {
            if color {
                c.color_unsent = false;
            }
            if name.is_some_and(|n| n == c.name) {
                c.name_unsent = false;
            }
        }
        self.save_calendars();
    }

    /// Delete a calendar and its events from this computer. For an account's calendar
    /// the server's copy is deleted first, by the caller.
    pub fn remove_calendar(&mut self, calendar: &str) {
        self.drop_calendar(calendar);
        self.save_calendars();
        self.save_book();
    }

    /// Events and tasks in `calendar`, and how many of them have changes not yet sent.
    pub fn count_in(&self, calendar: &str) -> (usize, usize) {
        let mine = || self.entries.iter().filter(|e| e.calendar == calendar);
        let unsent = mine().filter(|e| self.book.dirty.contains(&e.id)).count()
            + self
                .book
                .tombstones
                .iter()
                .filter(|t| t.calendar == calendar)
                .count();
        (mine().count(), unsent)
    }

    /// Changes made here that `account` has not sent yet.
    pub fn unsent_for(&self, account: &str) -> usize {
        self.dirty()
            .filter(|e| self.account_of(&e.calendar) == Some(account))
            .count()
            + self
                .book
                .tombstones
                .iter()
                .filter(|t| t.account == account)
                .count()
    }

    /// Forget an account: its calendars and events leave this computer, unsent changes
    /// included. The server is not touched.
    pub fn drop_account(&mut self, account: &str) {
        let cals: Vec<String> = self
            .calendars
            .iter()
            .filter(|c| c.account.as_deref() == Some(account))
            .map(|c| c.id.clone())
            .collect();
        for cal in &cals {
            self.drop_calendar(cal);
        }
        self.book.tombstones.retain(|t| t.account != account);
        self.save_calendars();
        self.save_book();
    }

    fn drop_calendar(&mut self, cal: &str) {
        let ids: Vec<String> = self
            .entries
            .iter()
            .filter(|e| e.calendar == cal)
            .map(|e| e.id.clone())
            .collect();
        for id in &ids {
            self.book.remote.remove(id);
            self.book.dirty.remove(id);
        }
        self.entries.retain(|e| e.calendar != cal);
        self.next_rev += 1;
        self.book.states.remove(cal);
        self.book.tombstones.retain(|t| t.calendar != cal);
        self.calendars.retain(|c| c.id != cal);
        if let Some(dir) = &self.dir {
            let _ = fs::remove_dir_all(dir.join("events").join(cal));
        }
    }

    // -- changes from a server -----------------------------------------------------------
    //
    // These are not undoable and upload nothing.

    /// The account's calendars as the server listed them: new ones are added, gone ones
    /// dropped with their events, the rest renamed and recoloured (unless pinned).
    pub fn server_calendars(&mut self, account: &str, listed: &[ServerCalendar]) {
        for s in listed {
            let id = remote_calendar_id(account, &s.href);
            match self.calendars.iter_mut().find(|c| c.id == id) {
                Some(c) => {
                    // The address as listed, which may be spelled differently from
                    // the one a calendar made here was given.
                    c.href = Some(s.href.clone());
                    if !c.name_unsent {
                        c.name = s.name.clone();
                    }
                    c.read_only = s.read_only;
                    c.events = s.events;
                    c.todos = s.todos;
                    if !c.color_pinned {
                        c.color = Tint::from_server(s.color.as_deref(), c.color);
                    }
                }
                None => {
                    let used = self.calendars.len();
                    let fallback = Tint::NAMED[used % 5];
                    self.calendars.push(Calendar {
                        id,
                        name: s.name.clone(),
                        color: Tint::from_server(s.color.as_deref(), fallback),
                        visible: true,
                        account: Some(account.to_string()),
                        href: Some(s.href.clone()),
                        read_only: s.read_only,
                        color_pinned: false,
                        color_unsent: false,
                        name_unsent: false,
                        events: s.events,
                        todos: s.todos,
                    });
                }
            }
        }
        let gone: Vec<String> = self
            .calendars
            .iter()
            .filter(|c| c.account.as_deref() == Some(account))
            .filter(|c| {
                !listed
                    .iter()
                    .any(|s| c.href.as_deref() == Some(s.href.as_str()))
            })
            .map(|c| c.id.clone())
            .collect();
        for cal in &gone {
            self.drop_calendar(cal);
        }
        self.save_calendars();
        self.save_book();
    }

    pub fn sync_state(&self, calendar: &str) -> CalState {
        self.book.states.get(calendar).cloned().unwrap_or_default()
    }

    pub fn set_sync_state(&mut self, calendar: &str, state: CalState) {
        self.book.states.insert(calendar.to_string(), state);
        self.save_book();
    }

    /// Where an entry lives on its server, if it has been there.
    pub fn remote(&self, entry: &str) -> Option<&Remote> {
        self.book.remote.get(entry)
    }

    #[cfg(test)]
    pub fn is_dirty(&self, entry: &str) -> bool {
        self.book.dirty.contains(entry)
    }

    pub fn dirty(&self) -> impl Iterator<Item = &Entry> {
        self.book.dirty.iter().filter_map(|id| self.entry(id))
    }

    pub fn tombstones(&self, account: &str) -> Vec<Tombstone> {
        self.book
            .tombstones
            .iter()
            .filter(|t| t.account == account)
            .cloned()
            .collect()
    }

    /// An upload went through. The entry stays dirty if it changed again meanwhile.
    pub fn uploaded(&mut self, entry: &str, rev: u64, remote: Remote) {
        if self.entry(entry).is_none() {
            return;
        }
        self.book.remote.insert(entry.to_string(), remote);
        if self.rev(entry) == rev {
            self.book.dirty.remove(entry);
        }
        self.save_book();
    }

    /// An upload lost to a newer copy on the server, which the same sync fetches.
    pub fn lost(&mut self, entry: &str, href: String) {
        self.book
            .remote
            .insert(entry.to_string(), Remote { href, etag: None });
        self.book.dirty.remove(entry);
        self.save_book();
    }

    pub fn has_tombstones(&self) -> bool {
        !self.book.tombstones.is_empty()
    }

    /// The server no longer has an entry an upload was for.
    pub fn gone(&mut self, entry: &str) {
        if let Some(i) = self.entries.iter().position(|e| e.id == entry) {
            let e = self.entries.remove(i);
            self.delete_file(&e);
        }
        self.book.remote.remove(entry);
        self.book.dirty.remove(entry);
        self.bump(entry);
        self.save_book();
    }

    pub fn deleted_upstream(&mut self, tomb: &Tombstone) {
        self.book
            .tombstones
            .retain(|t| !(t.href == tomb.href && t.account == tomb.account));
        self.save_book();
    }

    /// A server's copy of the object at `href` in `calendar`, new or changed.
    pub fn server_put(
        &mut self,
        calendar: &str,
        href: &str,
        etag: Option<String>,
        obj: CalendarObject,
    ) {
        let found = self.entry_at(calendar, href);
        if let Some(id) = &found
            && self.book.dirty.contains(id)
        {
            // Changed here too: the upload goes first, and loses if this is newer.
            return;
        }
        let id = found.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let e = Entry {
            id: id.clone(),
            calendar: calendar.to_string(),
            obj,
        };
        match self.entries.iter().position(|x| x.id == id) {
            Some(i) => self.entries[i] = e,
            None => self.entries.push(e),
        }
        self.book.remote.insert(
            id.clone(),
            Remote {
                href: href.to_string(),
                etag,
            },
        );
        self.persist(&id);
        self.bump(&id);
    }

    pub fn server_delete(&mut self, calendar: &str, href: &str) {
        if let Some(id) = self.entry_at(calendar, href) {
            if let Some(i) = self.entries.iter().position(|e| e.id == id) {
                let e = self.entries.remove(i);
                self.delete_file(&e);
            }
            self.book.remote.remove(&id);
            self.book.dirty.remove(&id);
            self.bump(&id);
        }
    }

    fn entry_at(&self, calendar: &str, href: &str) -> Option<String> {
        self.book
            .remote
            .iter()
            .find(|(id, r)| {
                r.href == href && self.entry(id).is_some_and(|e| e.calendar == calendar)
            })
            .map(|(id, _)| id.clone())
    }

    pub fn flush_book(&self) {
        self.save_book();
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

    fn delete_file(&self, e: &Entry) {
        if let Some(p) = self.path_of(e) {
            let _ = fs::remove_file(p);
        }
    }

    fn persist(&self, entry: &str) {
        let Some(e) = self.entry(entry) else {
            return;
        };
        let Some(path) = self.path_of(e) else {
            return;
        };
        if let Err(err) = write_atomic(&path, &e.obj.to_ics()) {
            eprintln!("icedcal: could not save {}: {err}", path.display());
        }
    }

    fn save_calendars(&self) {
        let Some(dir) = &self.dir else {
            return;
        };
        let res = serde_json::to_string_pretty(&self.calendars)
            .map_err(io::Error::other)
            .and_then(|json| write_atomic(&dir.join("calendars.json"), &json));
        if let Err(e) = res {
            eprintln!("icedcal: could not save calendars: {e}");
        }
    }

    fn save_book(&self) {
        let Some(dir) = &self.dir else {
            return;
        };
        let res = serde_json::to_string(&self.book)
            .map_err(io::Error::other)
            .and_then(|json| write_atomic(&dir.join("sync.json"), &json));
        if let Err(e) = res {
            eprintln!("icedcal: could not save sync state: {e}");
        }
    }
}

fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)
}

/// A calendar from an account gets an id from the account and its address, so it is
/// the same one each time the server lists it.
pub fn remote_calendar_id(account: &str, href: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in href.trim_end_matches('/').bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    format!("{}-{:08x}", &account[..account.len().min(8)], h as u32)
}

fn entry_instances(
    e: &Entry,
    color: Tint,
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
    let (recurring, rule_text) = series_of(e, tz);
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
            if item.kind() != ItemKind::Event {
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
                alarms: item.alarms(),
                task: None,
            })
        })
        .collect()
}

/// Whether the entry repeats, and its rule in words.
fn series_of(e: &Entry, tz: Tz) -> (bool, Option<String>) {
    let master = e.obj.master();
    let recurring = master.is_some_and(Item::is_recurring);
    let text = master.filter(|_| recurring).map(|m| {
        let start = m
            .anchor()
            .map(|s| local_of(&s, tz).date())
            .unwrap_or_default();
        m.rrule()
            .and_then(|r| Rule::from_rrule(&r, start, tz))
            .map(|r| r.describe(start))
            .unwrap_or_else(|| "Repeats".to_string())
    });
    (recurring, text)
}

/// One task occurrence as the task list shows it.
fn task_instance(e: &Entry, color: Tint, o: &Occurrence, tz: Tz) -> Instance {
    let item = &e.obj.items[o.item_index];
    let (recurring, rule_text) = series_of(e, tz);
    let due = o.end.as_ref();
    let shown = due.or(o.start.as_ref());
    let at = shown.map(|t| local_of(t, tz)).unwrap_or_default();
    Instance {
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
        start: at,
        end: at,
        all_day: shown.is_none_or(IcalTime::is_date),
        recurring,
        changed: o.is_override,
        rule_text,
        alarms: item.alarms(),
        task: Some(Task {
            due: due.map(|t| local_of(t, tz)),
            status: item.todo_status(),
            completed: item
                .completed_at()
                .map(|u| u.with_timezone(&tz).naive_local()),
            priority: item.priority(),
        }),
    }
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
    /// The alarms to have instead; `None` leaves them alone.
    pub alarms: Option<Vec<Alarm>>,
    /// Tasks: the due time (with `all_day` for a date), or `Some(None)` for none.
    pub due: Option<Option<NaiveDateTime>>,
    /// Tasks: 1 (highest) to 9, or `Some(None)` for none.
    pub priority: Option<Option<u8>>,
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
            alarms: None,
            due: None,
            priority: None,
        }
    }

    /// A task's new due time.
    pub fn due(due: Option<NaiveDateTime>, all_day: bool) -> Self {
        Change {
            start: None,
            end: None,
            all_day: Some(all_day),
            due: Some(due),
            ..Change::times(NaiveDateTime::default(), NaiveDateTime::default())
        }
    }

    /// Apply to an item (the occurrence as the editor sees it).
    pub fn apply_to(&self, item: &mut Item, tz: Tz) {
        let opt = |s: &String| {
            if s.trim().is_empty() {
                None
            } else {
                Some(s.clone())
            }
        };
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
            item.set_end(Some(ical_of(
                e,
                all_day,
                old_end.as_ref().or(old_start.as_ref()),
                tz,
            )));
        }
        if let Some(due) = self.due {
            set_due(item, due, all_day, tz);
        }
        if let Some(p) = self.priority {
            item.set_priority(p);
        }
        if let Some(alarms) = &self.alarms {
            item.set_alarms(alarms.clone());
        }
        if let Some(rule) = &self.rule {
            match (rule, item.anchor()) {
                (Some(r), Some(dtstart)) => item.set_rrule(Some(&r.to_rrule(&dtstart, tz))),
                _ => item.set_rrule(None),
            }
        }
    }
}

/// Move a task's due time. A start moves along with it, keeping its distance; with no
/// due time left, a repeating task without a start stops repeating, having nothing
/// to repeat from.
fn set_due(item: &mut Item, due: Option<NaiveDateTime>, all_day: bool, tz: Tz) {
    let old_due = item.due();
    let old_start = item.start();
    let Some(d) = due else {
        item.set_due(None);
        if old_start.is_none() {
            item.set_rrule(None);
            item.component_mut().remove_properties("RDATE");
            item.component_mut().remove_properties("EXDATE");
        }
        return;
    };
    let new_due = ical_of(d, all_day, old_due.as_ref().or(old_start.as_ref()), tz);
    if let Some(s) = &old_start {
        let s_local = local_of(s, tz);
        let new_start = match &old_due {
            Some(od) => s_local + (d - local_of(od, tz)),
            None => s_local.min(d),
        };
        let new_start = if all_day {
            start_of_day(new_start.date())
        } else {
            new_start
        };
        if new_start != s_local || s.is_date() != all_day {
            item.set_start(Some(ical_of(new_start, all_day, Some(s), tz)));
        }
    }
    item.set_due(Some(new_due));
}

/// A new task.
pub fn new_task(
    title: &str,
    due: Option<NaiveDateTime>,
    all_day: bool,
    description: &str,
    rule: Option<&Rule>,
    priority: Option<u8>,
    tz: Tz,
) -> CalendarObject {
    let mut item = Item::new_todo(title);
    if title.trim().is_empty() {
        item.set_summary(None);
    }
    if let Some(d) = due {
        item.set_due(Some(if all_day {
            IcalTime::Date(d.date())
        } else {
            IcalTime::zoned(d, tz)
        }));
    }
    if !description.trim().is_empty() {
        item.set_description(Some(description));
    }
    item.set_priority(priority);
    if let (Some(r), Some(anchor)) = (rule, item.anchor()) {
        item.set_rrule(Some(&r.to_rrule(&anchor, tz)));
    }
    let mut obj = CalendarObject::new(item);
    obj.sync_timezones();
    obj
}

/// A new one-time or repeating event.
#[allow(clippy::too_many_arguments)] // the editor's fields, one by one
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
        Item::new_all_day_event(
            title,
            start.date(),
            add_days(end.date(), -1).max(start.date()),
        )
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
        store.begin();
        let obj = new_object(
            "Dentist",
            dt("2026-12-14 16:00"),
            dt("2026-12-14 16:45"),
            false,
            "",
            "",
            None,
            tz,
        );
        store.add("personal", obj);
        let lunch = new_object(
            "Lunch",
            dt("2026-12-14 12:00"),
            dt("2026-12-14 13:00"),
            false,
            "",
            "",
            None,
            tz,
        );
        store.add("work", lunch);
        assert_eq!(count(&store), 2);

        let reopened = Store::open(&dir).unwrap();
        let mut titles: Vec<String> = reopened
            .instances(day, crate::dates::add_days(day, 1), tz)
            .into_iter()
            .map(|i| i.title)
            .collect();
        titles.sort();
        assert_eq!(titles, ["Dentist", "Lunch"]);

        let changes = store.end();
        store.revert(changes);
        assert_eq!(count(&store), 0);
        assert_eq!(count(&Store::open(&dir).unwrap()), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Reminders saved from the editor follow the scope: one occurrence gets its own,
    /// the whole series changes every occurrence that had not been given its own.
    #[test]
    fn reminders_follow_the_scope() {
        use icedcal_core::{IcalDuration, Trigger};
        let tz: Tz = "Europe/Berlin".parse().unwrap();
        let rule = Rule::weekly(vec![0]);
        let mut store = Store::in_memory(
            vec![Calendar::local("c", "C", Tint::Named(CalColor::Green))],
            Vec::new(),
        );
        let mut obj = new_object(
            "Gym",
            dt("2026-12-14 18:00"),
            dt("2026-12-14 19:00"),
            false,
            "",
            "",
            Some(&rule),
            tz,
        );
        let alarm = |t: &str| {
            Alarm::display(
                Trigger::from_start(IcalDuration::parse(t).unwrap()),
                "Reminder",
            )
        };
        obj.items[0].set_alarms(vec![alarm("-PT15M")]);
        let id = store.add("c", obj);
        let weeks = |s: &Store| -> Vec<Vec<String>> {
            s.instances(
                dt("2026-12-14 00:00").date(),
                dt("2027-01-04 00:00").date(),
                tz,
            )
            .iter()
            .map(|i| {
                i.alarms
                    .iter()
                    .map(|a| a.trigger().map(|t| format!("{t:?}")).unwrap_or_default())
                    .collect()
            })
            .collect()
        };
        let edit = |s: &mut Store, nth: usize, scope: EditScope, trigger: &str| {
            let inst = s
                .instances(
                    dt("2026-12-14 00:00").date(),
                    dt("2027-01-04 00:00").date(),
                    tz,
                )
                .remove(nth);
            let change = Change {
                alarms: Some(vec![alarm(trigger)]),
                ..Change::times(inst.start, inst.end)
            };
            let out = s
                .entry(&id)
                .unwrap()
                .obj
                .edit(inst.rid.as_ref(), scope, tz, |it| change.apply_to(it, tz))
                .unwrap();
            s.apply(&id, out, None);
        };
        let fifteen = weeks(&store)[0].clone();

        edit(&mut store, 1, EditScope::ThisOccurrence, "-PT1H");
        let w = weeks(&store);
        assert_eq!(w.len(), 3);
        assert_eq!(w[0], fifteen);
        assert_ne!(w[1], fifteen);
        assert_eq!(w[2], fifteen);

        edit(&mut store, 0, EditScope::AllOccurrences, "PT0S");
        let w = weeks(&store);
        assert_eq!(w[0], w[2]);
        assert_ne!(w[0], fifteen);
        assert_ne!(w[1], w[0], "the occurrence with its own reminder keeps it");
    }

    /// Tasks: listed per occurrence, ticked off one at a time, and moved by their due
    /// time, a start going along.
    #[test]
    fn tasks_through_the_store() {
        use chrono::TimeZone;
        let tz: Tz = "Europe/Berlin".parse().unwrap();
        let now = tz
            .from_local_datetime(&dt("2026-12-13 12:00"))
            .unwrap()
            .with_timezone(&Utc);
        let cals = vec![Calendar::local("c", "C", Tint::Named(CalColor::Green))];
        let mut store = Store::in_memory(cals, Vec::new());
        let rule = Rule::weekly(vec![0]);
        let weekly = store.add(
            "c",
            new_task(
                "Bins",
                Some(dt("2026-12-07 00:00")),
                true,
                "",
                Some(&rule),
                Some(1),
                tz,
            ),
        );
        let once = store.add(
            "c",
            new_task(
                "Call",
                Some(dt("2026-12-15 17:00")),
                false,
                "",
                None,
                None,
                tz,
            ),
        );
        assert!(
            store
                .entry(&weekly)
                .unwrap()
                .obj
                .to_ics()
                .contains("RRULE:FREQ=WEEKLY")
        );
        assert!(
            store
                .instances(
                    dt("2026-12-01 00:00").date(),
                    dt("2027-01-01 00:00").date(),
                    tz
                )
                .is_empty(),
            "tasks stay off the grid"
        );

        let due = |s: &Store, id: &str| -> Vec<(Option<NaiveDateTime>, bool)> {
            s.tasks(now, tz)
                .into_iter()
                .filter(|t| t.id.entry == id)
                .map(|t| {
                    let k = t.task.unwrap();
                    (k.due, k.is_done())
                })
                .collect()
        };
        assert_eq!(
            due(&store, &weekly),
            [(Some(dt("2026-12-07 00:00")), false)]
        );

        // Ticking off the overdue one brings up the next.
        let t = store
            .tasks(now, tz)
            .into_iter()
            .find(|t| t.id.entry == weekly)
            .unwrap();
        let out = store
            .entry(&weekly)
            .unwrap()
            .obj
            .set_todo_done(t.rid.as_ref(), true, tz)
            .unwrap();
        store.apply(&weekly, out, None);
        assert_eq!(
            due(&store, &weekly),
            [
                (Some(dt("2026-12-14 00:00")), false),
                (Some(dt("2026-12-07 00:00")), true)
            ]
        );

        // Moving the whole series by its due date.
        let t = store
            .tasks(now, tz)
            .into_iter()
            .find(|t| t.id.entry == weekly && !t.task.as_ref().unwrap().is_done())
            .unwrap();
        let change = Change {
            title: Some("Bins out".into()),
            ..Change::due(Some(dt("2026-12-15 00:00")), true)
        };
        let out = store
            .entry(&weekly)
            .unwrap()
            .obj
            .edit(t.rid.as_ref(), EditScope::AllOccurrences, tz, |it| {
                change.apply_to(it, tz)
            })
            .unwrap();
        store.apply(&weekly, out, None);
        let open: Vec<_> = store
            .tasks(now, tz)
            .into_iter()
            .filter(|t| t.id.entry == weekly && !t.task.as_ref().unwrap().is_done())
            .collect();
        assert_eq!(open.len(), 1);
        assert_eq!(
            (open[0].title.as_str(), open[0].task.as_ref().unwrap().due),
            ("Bins out", Some(dt("2026-12-15 00:00")))
        );

        // A start keeps its distance from the due time; no due time, no repeating.
        let mut item = store.entry(&once).unwrap().obj.items[0].clone();
        item.set_start(Some(IcalTime::zoned(dt("2026-12-15 09:00"), tz)));
        Change::due(Some(dt("2026-12-16 18:00")), false).apply_to(&mut item, tz);
        assert_eq!(
            item.start().map(|s| local_of(&s, tz)),
            Some(dt("2026-12-16 10:00"))
        );
        assert_eq!(
            item.due().map(|s| local_of(&s, tz)),
            Some(dt("2026-12-16 18:00"))
        );
        let mut series = store.entry(&weekly).unwrap().obj.items[0].clone();
        Change::due(None, true).apply_to(&mut series, tz);
        assert!(series.due().is_none() && !series.is_recurring());
        assert_eq!(series.priority(), Some(1));
    }

    /// What an account has to upload follows every kind of change, undo included,
    /// and changes from the server are neither uploaded nor undone.
    #[test]
    fn uploads_follow_changes() {
        let tz: Tz = "Europe/Berlin".parse().unwrap();
        let acc = "0123456789abcdef";
        let mut store = Store::in_memory(
            vec![Calendar::local(
                "here",
                "Here",
                Tint::Named(CalColor::Green),
            )],
            Vec::new(),
        );
        let listed = [ServerCalendar {
            href: "/dav/cal/".into(),
            name: "Cal".into(),
            color: Some("#ff8800".into()),
            read_only: false,
            events: true,
            todos: true,
        }];
        store.server_calendars(acc, &listed);
        let cal = remote_calendar_id(acc, "/dav/cal/");
        assert_eq!(
            store.calendar(&cal).unwrap().color,
            Tint::Rgb(crate::theme::Rgba::new(255, 136, 0, 1.0))
        );
        let obj = || {
            new_object(
                "Gym",
                dt("2026-12-14 18:00"),
                dt("2026-12-14 19:00"),
                false,
                "",
                "",
                None,
                tz,
            )
        };

        // A new event goes up; once it has, it is clean.
        let id = store.add(&cal, obj());
        assert_eq!(store.accounts_to_push(), [acc]);
        let rev = store.rev(&id);
        store.uploaded(
            &id,
            rev,
            Remote {
                href: "/dav/cal/gym.ics".into(),
                etag: Some("e1".into()),
            },
        );
        assert!(store.accounts_to_push().is_empty());

        // Deleting leaves a tombstone; undoing before it goes up revives the server copy.
        store.begin();
        store.remove(&id);
        let changes = store.end();
        assert_eq!(store.tombstones(acc).len(), 1);
        store.revert(changes);
        assert!(store.tombstones(acc).is_empty());
        assert_eq!(store.remote(&id).unwrap().etag.as_deref(), Some("e1"));
        assert!(store.is_dirty(&id));

        // Moving to a calendar on this computer deletes it upstream.
        store.move_to(&id, "here");
        assert_eq!(store.tombstones(acc)[0].href, "/dav/cal/gym.ics");
        assert!(!store.is_dirty(&id));

        // A server's change is not an upload, and the server dropping the calendar
        // takes its events along.
        store.server_put(&cal, "/dav/cal/run.ics", Some("e9".into()), obj());
        assert_eq!(
            store.entries.iter().filter(|e| e.calendar == cal).count(),
            1
        );
        assert!(store.dirty().next().is_none());
        store.server_calendars(acc, &[]);
        assert!(store.calendar(&cal).is_none());
        assert!(store.entries.iter().all(|e| e.calendar == "here"));
    }

    /// Calendars made, renamed and deleted here.
    #[test]
    fn calendars_made_here() {
        let tz: Tz = "Europe/Berlin".parse().unwrap();
        let dir = std::env::temp_dir().join(format!("icedcal-cals-{}", uuid::Uuid::new_v4()));
        let mut store = Store::open(&dir).unwrap();
        let mut errands = Calendar::local("errands", "Errands", Tint::Named(CalColor::Red));
        errands.events = false;
        store.add_calendar(errands);
        store.rename_calendar("errands", "Chores");
        let c = store.calendar("errands").unwrap();
        assert_eq!(
            (c.name.as_str(), c.events, c.todos),
            ("Chores", false, true)
        );
        // On this computer, a name has nowhere to go.
        assert!(!c.name_unsent);

        // A change to an event in it, then the calendar goes: undo leaves it gone.
        let id = store.add(
            "errands",
            new_task("Stamps", None, true, "", None, None, tz),
        );
        store.begin();
        store.remove(&id);
        let changes = store.end();
        assert_eq!(store.count_in("errands"), (0, 0));
        store.add("errands", new_task("Post", None, true, "", None, None, tz));
        assert_eq!(store.count_in("errands"), (1, 0));
        store.remove_calendar("errands");
        store.revert(changes);
        assert!(store.calendar("errands").is_none());
        assert!(store.entries.iter().all(|e| e.calendar != "errands"));
        assert!(!dir.join("events").join("errands").exists());

        let store = Store::open(&dir).unwrap();
        assert_eq!(
            store
                .calendars
                .iter()
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>(),
            ["personal", "work"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An account calendar's new name waits for the server, and a listing does not
    /// put the old one back meanwhile.
    #[test]
    fn renames_wait_for_the_server() {
        let acc = "0123456789abcdef";
        let mut store = Store::in_memory(Vec::new(), Vec::new());
        let listed = |name: &str, href: &str| ServerCalendar {
            href: href.into(),
            name: name.into(),
            color: None,
            read_only: false,
            events: true,
            todos: true,
        };
        store.server_calendars(acc, &[listed("Cal", "https://dav/cal/")]);
        let cal = remote_calendar_id(acc, "https://dav/cal/");
        store.rename_calendar(&cal, "Home");
        assert!(store.calendar(&cal).unwrap().name_unsent);
        assert_eq!(store.unsent_for(acc), 0);

        store.server_calendars(acc, &[listed("Cal", "https://dav/cal/")]);
        assert_eq!(store.calendar(&cal).unwrap().name, "Home");
        // Sent, but renamed again meanwhile: the newer name still has to go.
        store.rename_calendar(&cal, "House");
        store.patch_sent(&cal, Some("Home"), false);
        assert!(store.calendar(&cal).unwrap().name_unsent);
        store.patch_sent(&cal, Some("House"), false);
        assert!(!store.calendar(&cal).unwrap().name_unsent);

        // The same calendar listed at a differently spelled address stays.
        store.server_calendars(acc, &[listed("House", "https://dav/cal")]);
        let c = store.calendar(&cal).unwrap();
        assert_eq!(c.href.as_deref(), Some("https://dav/cal"));
        assert_eq!(store.calendars.len(), 1);
    }
}
