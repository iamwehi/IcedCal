//! Todos (VTODO): where one stands, which occurrence of a repeating one is the one
//! to do, and ticking it off.
//!
//! A repeating todo is done one occurrence at a time: ticking it off writes an
//! override (RECURRENCE-ID) with STATUS:COMPLETED, as Thunderbird does, and leaves
//! the series open. A list shows one occurrence per series, the
//! [current](CalendarObject::current_todo) one.

use chrono::{DateTime, Duration, Utc};
use chrono_tz::Tz;

use crate::edit::{EditError, EditOutcome, EditScope};
use crate::expand::{Occurrence, RecurrenceError};
use crate::ical::IcalTime;
use crate::model::{CalendarObject, Item, ItemKind};

/// How far back and ahead a series is looked at in one go.
const SPAN: Duration = Duration::days(400);
/// How many spans ahead to look for the next open occurrence.
const AHEAD_SPANS: i32 = 5;

/// Where a todo stands (STATUS, with COMPLETED read as done).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TodoStatus {
    NeedsAction,
    InProcess,
    Completed,
    Cancelled,
}

impl TodoStatus {
    /// Completed or cancelled: nothing left to do.
    pub fn is_closed(self) -> bool {
        matches!(self, TodoStatus::Completed | TodoStatus::Cancelled)
    }
}

impl Item {
    pub fn todo_status(&self) -> TodoStatus {
        match self.status().as_deref() {
            Some("CANCELLED") => TodoStatus::Cancelled,
            _ if self.is_completed() => TodoStatus::Completed,
            Some("IN-PROCESS") => TodoStatus::InProcess,
            _ => TodoStatus::NeedsAction,
        }
    }
}

/// When an occurrence counts as happening: its start, else its due time.
fn moment(o: &Occurrence, tz: Tz) -> Option<DateTime<Utc>> {
    o.start.as_ref().or(o.end.as_ref()).map(|t| t.to_utc(tz))
}

/// The occurrence a single item stands for, dated or not.
fn single(index: usize, item: &Item) -> Occurrence {
    Occurrence {
        item_index: index,
        recurrence_id: item.recurrence_id(),
        start: item.start(),
        end: item.end(),
        is_override: item.recurrence_id().is_some(),
    }
}

impl CalendarObject {
    fn is_todo(&self) -> bool {
        self.items
            .first()
            .is_some_and(|i| i.kind() == ItemKind::Todo)
    }

    fn open(&self, o: &Occurrence) -> bool {
        !self.items[o.item_index].todo_status().is_closed()
    }

    /// The occurrence of a todo that is still to be done, or `None` when there is
    /// nothing left to do (or this is not a todo).
    ///
    /// A one-time todo stands for itself until it is closed. For a repeating one this
    /// is the latest occurrence that has come round by `now` if it is still open
    /// (older ones left undone are passed over), else the next open one after `now`.
    /// A series whose master is closed is done as a whole.
    pub fn current_todo(
        &self,
        now: DateTime<Utc>,
        local_tz: Tz,
    ) -> Result<Option<Occurrence>, RecurrenceError> {
        if !self.is_todo() {
            return Ok(None);
        }
        let Some(mi) = self.items.iter().position(|i| i.recurrence_id().is_none()) else {
            // Only some occurrences were shared with us: the earliest open one.
            let mut open: Vec<Occurrence> = self
                .items
                .iter()
                .enumerate()
                .map(|(i, it)| single(i, it))
                .filter(|o| self.open(o))
                .collect();
            open.sort_by_key(|o| moment(o, local_tz));
            return Ok(open.into_iter().next());
        };
        let master = &self.items[mi];
        if master.todo_status().is_closed() {
            return Ok(None);
        }
        if !master.is_recurring() || master.anchor().is_none() {
            return Ok(Some(single(mi, master)));
        }

        let past = self.occurrences(now - SPAN, now + Duration::seconds(1), local_tz)?;
        if let Some(last) = past
            .into_iter()
            .rfind(|o| moment(o, local_tz).is_some_and(|m| m <= now))
            && self.open(&last)
        {
            return Ok(Some(last));
        }
        for n in 0..AHEAD_SPANS {
            let from = now + Duration::seconds(1) + SPAN * n;
            let next = self
                .occurrences(from, from + SPAN, local_tz)?
                .into_iter()
                .filter(|o| moment(o, local_tz).is_some_and(|m| m > now))
                .find(|o| self.open(o));
            if next.is_some() {
                return Ok(next);
            }
        }
        Ok(None)
    }

    /// The todo's closed parts: a completed or cancelled one-time todo, the closed
    /// master of a series, and occurrences of a series ticked off one by one.
    pub fn closed_todos(&self) -> Vec<Occurrence> {
        if !self.is_todo() {
            return Vec::new();
        }
        self.items
            .iter()
            .enumerate()
            .filter(|(_, it)| it.todo_status().is_closed())
            .map(|(i, it)| single(i, it))
            .collect()
    }

    /// Tick an occurrence off, or open it again. `recurrence_id` comes from
    /// [`Self::current_todo`] or [`Self::closed_todos`]; `None` means the todo as a
    /// whole, which for a series closes or reopens every occurrence at once.
    pub fn set_todo_done(
        &self,
        recurrence_id: Option<&IcalTime>,
        done: bool,
        local_tz: Tz,
    ) -> Result<EditOutcome, EditError> {
        let scope = if recurrence_id.is_some() {
            EditScope::ThisOccurrence
        } else {
            EditScope::AllOccurrences
        };
        self.edit(recurrence_id, scope, local_tz, |item| {
            if item.is_completed() != done {
                item.set_completed(done);
            } else if !done && item.todo_status() == TodoStatus::Cancelled {
                item.set_completed(false);
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ical::RecurRule;
    use chrono::{NaiveDate, NaiveDateTime, TimeZone};

    const TZ: Tz = Tz::Europe__Berlin;

    fn at(s: &str) -> DateTime<Utc> {
        let n = NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap();
        TZ.from_local_datetime(&n).unwrap().with_timezone(&Utc)
    }

    fn date(m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, d).unwrap()
    }

    fn weekly(due: NaiveDate) -> CalendarObject {
        let mut t = Item::new_todo("Water plants");
        t.set_due(Some(IcalTime::Date(due)));
        t.set_rrule(Some(&RecurRule::parse("FREQ=WEEKLY")));
        CalendarObject::new(t)
    }

    fn due_of(o: &Occurrence) -> NaiveDate {
        o.end.as_ref().unwrap().date()
    }

    #[test]
    fn statuses() {
        let mut t = Item::new_todo("x");
        assert_eq!(t.todo_status(), TodoStatus::NeedsAction);
        t.set_status(Some("IN-PROCESS"));
        assert_eq!(t.todo_status(), TodoStatus::InProcess);
        t.set_completed(true);
        assert_eq!(t.todo_status(), TodoStatus::Completed);
        t.set_status(Some("CANCELLED"));
        assert_eq!(t.todo_status(), TodoStatus::Cancelled);
        assert!(t.todo_status().is_closed());
    }

    #[test]
    fn a_one_time_todo_stands_for_itself() {
        let obj = CalendarObject::new(Item::new_todo("No date"));
        let cur = obj
            .current_todo(at("2026-12-13 10:00"), TZ)
            .unwrap()
            .unwrap();
        assert_eq!((cur.start, cur.end, cur.recurrence_id), (None, None, None));
        assert!(obj.closed_todos().is_empty());

        let out = obj.set_todo_done(None, true, TZ).unwrap().updated.unwrap();
        assert!(
            out.current_todo(at("2026-12-13 10:00"), TZ)
                .unwrap()
                .is_none()
        );
        assert_eq!(out.closed_todos().len(), 1);
        let back = out.set_todo_done(None, false, TZ).unwrap().updated.unwrap();
        assert!(
            back.current_todo(at("2026-12-13 10:00"), TZ)
                .unwrap()
                .is_some()
        );

        let mut ev = CalendarObject::new(Item::new_event(
            "Not a todo",
            IcalTime::Date(date(12, 1)),
            IcalTime::Date(date(12, 2)),
        ));
        assert!(
            ev.current_todo(at("2026-12-13 10:00"), TZ)
                .unwrap()
                .is_none()
        );
        ev.items[0].set_status(Some("CANCELLED"));
        assert!(ev.closed_todos().is_empty());
    }

    /// The latest occurrence that has come round is the one to do; once it is ticked
    /// off the next one is, and older undone ones are passed over.
    #[test]
    fn a_series_is_done_one_occurrence_at_a_time() {
        // Due on Mondays from 7 Dec. Sunday 13 Dec: the 7 Dec one is overdue.
        let obj = weekly(date(12, 7));
        let now = at("2026-12-13 10:00");
        let cur = obj.current_todo(now, TZ).unwrap().unwrap();
        assert_eq!(due_of(&cur), date(12, 7));

        let rid = cur.recurrence_id.clone().unwrap();
        let done = obj
            .set_todo_done(Some(&rid), true, TZ)
            .unwrap()
            .updated
            .unwrap();
        assert!(
            !done.master().unwrap().is_completed(),
            "the series stays open"
        );
        let cur = done.current_todo(now, TZ).unwrap().unwrap();
        assert_eq!(due_of(&cur), date(12, 14));
        let closed = done.closed_todos();
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].recurrence_id.as_ref(), Some(&rid));

        // A week on, with 14 Dec left undone, it is 21 Dec's turn on that day.
        assert_eq!(
            due_of(
                &done
                    .current_todo(at("2026-12-21 08:00"), TZ)
                    .unwrap()
                    .unwrap()
            ),
            date(12, 21)
        );
        assert_eq!(
            due_of(
                &done
                    .current_todo(at("2026-12-20 08:00"), TZ)
                    .unwrap()
                    .unwrap()
            ),
            date(12, 14)
        );

        // Opening it again brings it back.
        let reopened = done
            .set_todo_done(Some(&rid), false, TZ)
            .unwrap()
            .updated
            .unwrap();
        assert_eq!(
            due_of(&reopened.current_todo(now, TZ).unwrap().unwrap()),
            date(12, 7)
        );
        assert!(reopened.closed_todos().is_empty());

        // Closing the whole series closes everything.
        let all = obj.set_todo_done(None, true, TZ).unwrap().updated.unwrap();
        assert!(all.current_todo(now, TZ).unwrap().is_none());
    }

    #[test]
    fn a_series_not_yet_begun_or_finished() {
        let obj = weekly(date(12, 21));
        let cur = obj
            .current_todo(at("2026-12-13 10:00"), TZ)
            .unwrap()
            .unwrap();
        assert_eq!(due_of(&cur), date(12, 21));

        // Two occurrences, both ticked off: nothing left.
        let mut t = Item::new_todo("Twice");
        t.set_due(Some(IcalTime::Date(date(12, 1))));
        t.set_rrule(Some(&RecurRule::parse("FREQ=DAILY;COUNT=2")));
        let mut obj = CalendarObject::new(t);
        for d in [1, 2] {
            let rid = IcalTime::Date(date(12, d));
            obj = obj
                .set_todo_done(Some(&rid), true, TZ)
                .unwrap()
                .updated
                .unwrap();
        }
        assert!(
            obj.current_todo(at("2026-12-13 10:00"), TZ)
                .unwrap()
                .is_none()
        );
        assert_eq!(obj.closed_todos().len(), 2);
    }

    /// With DTSTART, an occurrence comes round when it starts, not when it is due.
    #[test]
    fn started_occurrences_come_round() {
        let mut t = Item::new_todo("Report");
        let start = IcalTime::zoned(date(12, 7).and_hms_opt(9, 0, 0).unwrap(), TZ);
        t.set_start(Some(start));
        t.set_due(Some(IcalTime::zoned(
            date(12, 11).and_hms_opt(17, 0, 0).unwrap(),
            TZ,
        )));
        t.set_rrule(Some(&RecurRule::parse("FREQ=WEEKLY")));
        let obj = CalendarObject::new(t);
        // Mon 14 Dec 10:00: this week's has started though last week's is overdue.
        let cur = obj
            .current_todo(at("2026-12-14 10:00"), TZ)
            .unwrap()
            .unwrap();
        assert_eq!(cur.start.unwrap().date(), date(12, 14));
        assert_eq!(cur.end.unwrap().date(), date(12, 18));
    }
}
