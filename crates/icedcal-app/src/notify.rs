//! Reminders going off: which alarms are due, and showing them.
//!
//! The window checks every few seconds. Alarms for the next hours are worked out once
//! and kept until an event changes. How far it has checked is kept in
//! `reminders.json`, so a reminder is shown once, and one that came due while IcedCal
//! was closed still shows when it opens, if its event has not ended.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, NaiveDateTime, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

use crate::dates::{fmt_due, fmt_when};
use crate::store::{Store, local_of};

/// How far ahead the alarms are worked out at a time.
const AHEAD: Duration = Duration::hours(6);
/// A reminder this late is still shown if its event has not ended.
const FRESH: Duration = Duration::minutes(2);
/// How far back a reminder missed while the window was closed can be.
const LOOK_BACK: Duration = Duration::days(7);
/// How often the checked time is written when nothing went off.
const SAVE_EVERY: Duration = Duration::minutes(1);

/// A reminder to show.
#[derive(Clone, Debug, PartialEq)]
pub struct Due {
    pub at: DateTime<Utc>,
    pub entry: String,
    /// The occurrence it is for (its original start), if one.
    pub rid: Option<i64>,
    pub title: String,
    pub location: String,
    pub start: Option<NaiveDateTime>,
    pub end: Option<NaiveDateTime>,
    pub all_day: bool,
    /// When the event is over (a task is due); a late reminder is dropped after this.
    pub ends: Option<DateTime<Utc>>,
    /// A task's reminder: `end` is when it is due.
    pub task: bool,
}

impl Due {
    pub fn title(&self) -> String {
        if self.title.trim().is_empty() {
            "No title".into()
        } else {
            self.title.clone()
        }
    }

    /// "Mon 14 Dec, 10:00 – 11:00" ("Due Mon 14 Dec, 10:00" for a task), and the place
    /// on a second line.
    pub fn body(&self, h24: bool) -> String {
        let mut out = match (self.start, self.end) {
            (_, Some(due)) if self.task => format!("Due {}", fmt_due(due, self.all_day, h24)),
            (Some(s), Some(e)) => fmt_when(s, e.max(s), self.all_day, h24),
            (Some(s), None) | (None, Some(s)) => fmt_when(s, s, self.all_day, h24),
            (None, None) => String::new(),
        };
        if !self.location.trim().is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(self.location.trim());
        }
        out
    }
}

/// What the cached alarms were worked out from.
#[derive(Clone, Debug, PartialEq)]
struct Key {
    version: u64,
    visible: Vec<String>,
    tz: Tz,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    /// Unix seconds: every reminder up to here has been dealt with.
    checked: i64,
}

pub struct Reminders {
    checked: DateTime<Utc>,
    saved: DateTime<Utc>,
    path: Option<PathBuf>,
    key: Option<Key>,
    /// The alarms in `[from, to)`.
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    due: Vec<Due>,
}

impl Reminders {
    /// Pick up from `reminders.json` in `dir`; without one, from `now`.
    pub fn open(dir: Option<&Path>, now: DateTime<Utc>) -> Self {
        let path = dir.map(|d| d.join("reminders.json"));
        let checked = path
            .as_ref()
            .and_then(|p| fs::read(p).ok())
            .and_then(|b| serde_json::from_slice::<Saved>(&b).ok())
            .and_then(|s| DateTime::from_timestamp(s.checked, 0))
            .filter(|t| *t <= now)
            .unwrap_or(now);
        Reminders {
            checked,
            saved: checked,
            path,
            key: None,
            from: now,
            to: now,
            due: Vec::new(),
        }
    }

    /// The reminders that came due since the last check, oldest first. Late ones
    /// whose event is over are dropped, and of several late ones for the same
    /// occurrence only the last is kept.
    pub fn check(&mut self, store: &Store, tz: Tz, now: DateTime<Utc>) -> Vec<Due> {
        let since = self.checked.max(now - LOOK_BACK);
        if now <= since {
            return Vec::new();
        }
        let key = Key {
            version: store.version(),
            visible: store
                .calendars
                .iter()
                .filter(|c| c.visible)
                .map(|c| c.id.clone())
                .collect(),
            tz,
        };
        if self.key.as_ref() != Some(&key) || since < self.from || now >= self.to {
            self.from = since;
            self.to = now + AHEAD;
            self.due = upcoming(store, tz, self.from, self.to);
            self.key = Some(key);
        }

        let mut out: Vec<Due> = Vec::new();
        let mut late: HashMap<(String, Option<i64>), usize> = HashMap::new();
        for d in self.due.iter().filter(|d| d.at > since && d.at <= now) {
            if d.at < now - FRESH {
                if d.ends.is_some_and(|e| e <= now) {
                    continue;
                }
                let k = (d.entry.clone(), d.rid);
                if let Some(&i) = late.get(&k) {
                    out[i] = d.clone();
                    continue;
                }
                late.insert(k, out.len());
            }
            out.push(d.clone());
        }

        self.checked = now;
        if !out.is_empty() || now - self.saved >= SAVE_EVERY {
            self.save();
        }
        out
    }

    fn save(&mut self) {
        self.saved = self.checked;
        if let Some(p) = &self.path {
            let text = serde_json::to_vec(&Saved {
                checked: self.checked.timestamp(),
            })
            .unwrap_or_default();
            let tmp = p.with_extension("json.tmp");
            if fs::write(&tmp, text)
                .and_then(|_| fs::rename(&tmp, p))
                .is_err()
            {
                eprintln!("icedcal: cannot write {}", p.display());
            }
        }
    }
}

/// Every reminder of a shown calendar in `[from, to)`, earliest first.
fn upcoming(store: &Store, tz: Tz, from: DateTime<Utc>, to: DateTime<Utc>) -> Vec<Due> {
    let mut out = Vec::new();
    for e in &store.entries {
        if !store.calendar(&e.calendar).is_some_and(|c| c.visible) {
            continue;
        }
        let alarms = match e.obj.alarms_between(from, to, tz, false) {
            Ok(a) => a,
            Err(err) => {
                eprintln!("icedcal: cannot work out reminders for {}: {err}", e.id);
                continue;
            }
        };
        for a in alarms {
            let item = &e.obj.items[a.item_index];
            let occ = a.occurrence.as_ref();
            let start = occ.and_then(|o| o.start.as_ref().or(o.end.as_ref()));
            let end = occ.and_then(|o| o.end.as_ref());
            let all_day = occ.is_some_and(|o| o.is_all_day());
            out.push(Due {
                at: a.at,
                entry: e.id.clone(),
                rid: occ
                    .and_then(|o| o.recurrence_id.as_ref())
                    .map(icedcal_core::IcalTime::recurrence_key),
                title: item.summary().unwrap_or_default(),
                location: item.location().unwrap_or_default(),
                start: start.map(|t| local_of(t, tz)),
                end: end.map(|t| local_of(t, tz)),
                all_day,
                ends: end.or(start).map(|t| t.to_utc(tz)),
                task: item.kind() == icedcal_core::ItemKind::Todo,
            });
        }
    }
    out.sort_by_key(|d| d.at);
    out
}

/// Show a reminder as a system notification. Runs off the window's thread; the error,
/// if any, comes back as text.
pub async fn show(summary: String, body: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        notify_rust::Notification::new()
            .appname("IcedCal")
            .summary(&summary)
            .body(&body)
            .show()
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colors::Tint;
    use crate::store::{Calendar, Entry, new_object};
    use crate::theme::CalColor;
    use chrono::TimeZone;
    use icedcal_core::{Alarm, IcalDuration, Trigger};

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    fn store_with(tz: Tz, events: &[(&str, &str, &str, &[&str])]) -> Store {
        let entries = events
            .iter()
            .enumerate()
            .map(|(i, (title, start, end, triggers))| {
                let mut obj = new_object(title, dt(start), dt(end), false, "", "", None, tz);
                obj.items[0].set_alarms(
                    triggers
                        .iter()
                        .map(|t| {
                            Alarm::display(
                                Trigger::from_start(IcalDuration::parse(t).unwrap()),
                                "Reminder",
                            )
                        })
                        .collect(),
                );
                Entry {
                    id: format!("e{i}"),
                    calendar: "c".into(),
                    obj,
                }
            })
            .collect();
        Store::in_memory(
            vec![Calendar::local("c", "C", Tint::Named(CalColor::Green))],
            entries,
        )
    }

    fn at(tz: Tz, s: &str) -> DateTime<Utc> {
        tz.from_local_datetime(&dt(s)).unwrap().with_timezone(&Utc)
    }

    fn titles(d: &[Due]) -> Vec<String> {
        d.iter().map(|d| d.title.clone()).collect()
    }

    #[test]
    fn each_reminder_once_in_order() {
        let tz: Tz = "Europe/Berlin".parse().unwrap();
        let mut store = store_with(
            tz,
            &[
                (
                    "Standup",
                    "2026-12-14 09:00",
                    "2026-12-14 09:15",
                    &["-PT10M", "PT0S"],
                ),
                ("Lunch", "2026-12-14 12:00", "2026-12-14 13:00", &["-PT30M"]),
            ],
        );
        let mut r = Reminders::open(None, at(tz, "2026-12-14 08:00"));
        assert!(r.check(&store, tz, at(tz, "2026-12-14 08:49")).is_empty());
        let due = r.check(&store, tz, at(tz, "2026-12-14 08:50"));
        assert_eq!(titles(&due), ["Standup"]);
        assert_eq!(due[0].body(true), "Mon 14 Dec, 09:00 – 09:15");
        assert!(r.check(&store, tz, at(tz, "2026-12-14 08:55")).is_empty());
        assert_eq!(
            titles(&r.check(&store, tz, at(tz, "2026-12-14 09:00"))),
            ["Standup"]
        );

        // A change to the events is seen at the next check.
        store.calendars[0].visible = false;
        assert!(r.check(&store, tz, at(tz, "2026-12-14 11:31")).is_empty());
        store.calendars[0].visible = true;
        assert!(
            r.check(&store, tz, at(tz, "2026-12-14 11:32")).is_empty(),
            "11:30 was passed while hidden"
        );
    }

    /// A task's reminder counts from when it is due, and stops once it is done.
    #[test]
    fn tasks_remind_until_done() {
        use icedcal_core::Related;
        let tz: Tz = "Europe/Berlin".parse().unwrap();
        let rule = crate::rules::Rule::from_rrule(
            &icedcal_core::RecurRule::parse("FREQ=DAILY"),
            dt("2026-12-14 00:00").date(),
            tz,
        );
        let mut obj = crate::store::new_task(
            "Call back",
            Some(dt("2026-12-14 17:00")),
            false,
            "",
            rule.as_ref(),
            None,
            tz,
        );
        let before = IcalDuration::parse("-PT15M").unwrap();
        obj.items[0].set_alarms(vec![Alarm::display(
            Trigger::Relative {
                offset: before,
                related: Related::End,
            },
            "Reminder",
        )]);
        let day1 = obj
            .current_todo(at(tz, "2026-12-14 12:00"), tz)
            .unwrap()
            .unwrap()
            .recurrence_id
            .unwrap();
        let obj = obj
            .set_todo_done(Some(&day1), true, tz)
            .unwrap()
            .updated
            .unwrap();
        let store = Store::in_memory(
            vec![Calendar::local("c", "C", Tint::Named(CalColor::Green))],
            vec![Entry {
                id: "t".into(),
                calendar: "c".into(),
                obj,
            }],
        );
        let mut r = Reminders::open(None, at(tz, "2026-12-14 12:00"));
        assert!(
            r.check(&store, tz, at(tz, "2026-12-14 16:50")).is_empty(),
            "done for the 14th"
        );
        let due = r.check(&store, tz, at(tz, "2026-12-15 16:45"));
        assert_eq!(titles(&due), ["Call back"]);
        assert_eq!(due[0].body(true), "Due Tue 15 Dec, 17:00");
    }

    #[test]
    fn missed_while_closed() {
        let tz = Tz::UTC;
        let dir = std::env::temp_dir().join(format!("icedcal-rem-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let store = store_with(
            tz,
            &[
                ("Over", "2026-12-14 09:00", "2026-12-14 10:00", &["-PT10M"]),
                (
                    "Going on",
                    "2026-12-14 10:30",
                    "2026-12-14 12:00",
                    &["-P1D", "-PT1H", "-PT10M"],
                ),
            ],
        );
        let mut r = Reminders::open(Some(&dir), at(tz, "2026-12-13 08:00"));
        assert!(r.check(&store, tz, at(tz, "2026-12-13 08:01")).is_empty());
        // Opened again at 11:00: the finished event is not mentioned, and the one
        // still going on is mentioned once.
        let mut again = Reminders::open(Some(&dir), at(tz, "2026-12-14 11:00"));
        let due = again.check(&store, tz, at(tz, "2026-12-14 11:00"));
        assert_eq!(titles(&due), ["Going on"]);
        assert_eq!(due[0].at, at(tz, "2026-12-14 10:20"));
        // A fresh start has nothing to catch up on.
        let mut fresh = Reminders::open(None, at(tz, "2026-12-14 11:00"));
        assert!(
            fresh
                .check(&store, tz, at(tz, "2026-12-14 11:00"))
                .is_empty()
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
