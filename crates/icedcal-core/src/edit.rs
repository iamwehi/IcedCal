//! Editing and deleting items, including single occurrences of recurring series.
//!
//! All operations are pure: they take a [`CalendarObject`] and return what should be
//! written back to the server ([`EditOutcome`]). Nothing is uploaded here.
//!
//! The editing model: the caller gets the occurrence as a plain [`Item`] (via
//! [`CalendarObject::occurrence_item`] or implicitly through
//! [`CalendarObject::edit`]), changes it with ordinary setters, and picks an
//! [`EditScope`]. The difference between the item before and after the change is
//! then applied to the series according to that scope:
//!
//! - **This occurrence**: stored as an override (a component with RECURRENCE-ID).
//! - **All occurrences**: content changes go to the master and to overrides that had
//!   not customised that property; moving the occurrence moves the whole series by
//!   the same amount (overrides, EXDATEs and UNTIL follow along).
//! - **This and following**: the series is split. The original ends just before
//!   this occurrence and a new series (new UID, new resource) starts at it with the
//!   change applied.

use std::collections::BTreeSet;

use chrono::{Duration, Weekday};
use chrono_tz::Tz;

use crate::expand::{self, RecurrenceError};
use crate::ical::{IcalTime, Property, RecurRule};
use crate::model::{CalendarObject, Item, META_PROPS, TIMING_PROPS};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EditScope {
    ThisOccurrence,
    ThisAndFollowing,
    AllOccurrences,
}

/// What to write back after an edit or delete.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditOutcome {
    /// The new content of the edited resource; `None` means delete the resource.
    pub updated: Option<CalendarObject>,
    /// A new resource to create: the new half of a split series.
    pub created: Option<CalendarObject>,
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum EditError {
    #[error("{0} is not an occurrence of this series")]
    NoSuchOccurrence(IcalTime),
    #[error("the item has neither a start nor a due date")]
    Undated,
    #[error(transparent)]
    Recurrence(#[from] RecurrenceError),
}

impl CalendarObject {
    /// The item as it looks for one occurrence: what an editor should show.
    ///
    /// For an un-overridden occurrence this is the master with DTSTART/DTEND (or DUE)
    /// moved to the occurrence and RECURRENCE-ID set. The RRULE is left in, so an
    /// editor can show and change the recurrence for the "all" and "following"
    /// scopes; EXDATE/RDATE are removed. `None` gives the master itself.
    pub fn occurrence_item(&self, recurrence_id: Option<&IcalTime>) -> Result<Item, EditError> {
        let Some(rid) = recurrence_id else {
            return Ok(self.master().unwrap_or(&self.items[0]).clone());
        };
        if let Some(ov) = self.override_for(rid) {
            return Ok(ov.clone());
        }
        let master = self
            .master()
            .ok_or_else(|| EditError::NoSuchOccurrence(rid.clone()))?;
        let rid = master.in_anchor_form(rid);
        if !master.is_recurring() {
            return if master.anchor().as_ref() == Some(&rid) {
                Ok(master.clone())
            } else {
                Err(EditError::NoSuchOccurrence(rid))
            };
        }
        let tz = rid.timezone().unwrap_or(Tz::UTC);
        if !expand::is_instance(master, &rid, tz) {
            return Err(EditError::NoSuchOccurrence(rid));
        }
        let mut view = master.clone();
        retime(&mut view, master, &rid);
        let c = view.component_mut();
        c.remove_properties("RDATE");
        c.remove_properties("EXDATE");
        c.remove_properties("EXRULE");
        view.set_recurrence_id(Some(rid));
        Ok(view)
    }

    /// Change one occurrence (or the whole item) with `change`, applied per `scope`.
    ///
    /// `recurrence_id` comes from [`crate::Occurrence::recurrence_id`]; `None` edits a
    /// non-recurring item or the series as a whole. `local_tz` is the user's zone,
    /// used to interpret all-day and floating times.
    pub fn edit(
        &self,
        recurrence_id: Option<&IcalTime>,
        scope: EditScope,
        local_tz: Tz,
        change: impl FnOnce(&mut Item),
    ) -> Result<EditOutcome, EditError> {
        let master = self.master();
        let series = master.is_some_and(Item::is_recurring);

        // Non-recurring item, or one where only some occurrences were shared with us.
        if !series {
            let idx = match (recurrence_id, master) {
                (Some(rid), _) if self.override_for(rid).is_some() => {
                    self.override_index(rid).unwrap()
                }
                (_, Some(_)) => self
                    .items
                    .iter()
                    .position(|i| i.recurrence_id().is_none())
                    .unwrap(),
                (Some(rid), None) => return Err(EditError::NoSuchOccurrence(rid.clone())),
                (None, None) => 0,
            };
            let mut out = self.clone();
            let before = out.items[idx].clone();
            change(&mut out.items[idx]);
            if out.items[idx] != before {
                out.items[idx].touch();
            }
            out.sync_timezones();
            return Ok(EditOutcome {
                updated: Some(out),
                created: None,
            });
        }

        let master = master.unwrap();
        let anchor = master.anchor();
        let rid = match recurrence_id.or(anchor.as_ref()) {
            Some(r) => master.in_anchor_form(r),
            None => return Err(EditError::Undated),
        };
        let is_first = anchor
            .as_ref()
            .is_some_and(|a| a.recurrence_key() == rid.recurrence_key());

        let mut outcome = match scope {
            EditScope::ThisOccurrence => EditOutcome {
                updated: Some(self.edit_this(&rid, change)?),
                created: None,
            },
            EditScope::AllOccurrences => EditOutcome {
                updated: Some(self.edit_all(&rid, local_tz, change)?),
                created: None,
            },
            EditScope::ThisAndFollowing if is_first => EditOutcome {
                updated: Some(self.edit_all(&rid, local_tz, change)?),
                created: None,
            },
            EditScope::ThisAndFollowing => {
                let (head, tail) = self.split_at(&rid, local_tz)?;
                EditOutcome {
                    updated: Some(head),
                    created: Some(tail.edit_all(&rid, local_tz, change)?),
                }
            }
        };
        for obj in outcome.updated.iter_mut().chain(outcome.created.iter_mut()) {
            obj.sync_timezones();
        }
        Ok(outcome)
    }

    /// Delete one occurrence, this and following, or everything.
    pub fn delete(
        &self,
        recurrence_id: Option<&IcalTime>,
        scope: EditScope,
        local_tz: Tz,
    ) -> Result<EditOutcome, EditError> {
        let delete_all = EditOutcome {
            updated: None,
            created: None,
        };
        let Some(master) = self.master() else {
            // Only overrides: drop the one asked for.
            let Some(rid) = recurrence_id else {
                return Ok(delete_all);
            };
            let mut out = self.clone();
            let idx = out
                .override_index(rid)
                .ok_or_else(|| EditError::NoSuchOccurrence(rid.clone()))?;
            out.items.remove(idx);
            return Ok(if out.items.is_empty() {
                delete_all
            } else {
                EditOutcome {
                    updated: Some(out),
                    created: None,
                }
            });
        };
        let (Some(rid), true) = (recurrence_id, master.is_recurring()) else {
            return Ok(delete_all);
        };
        let rid = master.in_anchor_form(rid);
        let is_first = master
            .anchor()
            .is_some_and(|a| a.recurrence_key() == rid.recurrence_key());

        match scope {
            EditScope::AllOccurrences => Ok(delete_all),
            EditScope::ThisAndFollowing if is_first => Ok(delete_all),
            EditScope::ThisAndFollowing => {
                let (head, _) = self.split_at(&rid, local_tz)?;
                Ok(EditOutcome {
                    updated: Some(head),
                    created: None,
                })
            }
            EditScope::ThisOccurrence => {
                let mut out = self.clone();
                if let Some(i) = out.override_index(&rid) {
                    out.items.remove(i);
                }
                let m = out.master_mut().unwrap();
                m.add_exdate(&rid);
                m.touch();
                if series_is_empty(out.master().unwrap(), local_tz) {
                    return Ok(delete_all);
                }
                Ok(EditOutcome {
                    updated: Some(out),
                    created: None,
                })
            }
        }
    }

    fn edit_this(&self, rid: &IcalTime, change: impl FnOnce(&mut Item)) -> Result<Self, EditError> {
        let mut item = self.occurrence_item(Some(rid))?;
        let existing = self.override_index(rid);
        change(&mut item);
        let c = item.component_mut();
        for p in ["RRULE", "RDATE", "EXDATE", "EXRULE"] {
            c.remove_properties(p);
        }
        if existing.is_none() {
            item.set_recurrence_id(Some(rid.clone()));
        }
        item.touch();
        let mut out = self.clone();
        match existing {
            Some(i) => out.items[i] = item,
            None => out.items.push(item),
        }
        Ok(out)
    }

    fn edit_all(
        &self,
        rid: &IcalTime,
        local_tz: Tz,
        change: impl FnOnce(&mut Item),
    ) -> Result<Self, EditError> {
        let mi = self
            .items
            .iter()
            .position(|i| i.recurrence_id().is_none())
            .expect("caller checked for a master");
        let old_master = self.items[mi].clone();
        let before = self.occurrence_item(Some(rid))?;
        let mut after = before.clone();
        change(&mut after);

        let mut m = old_master.clone();

        // 1. Content (everything except timing and bookkeeping).
        let content = content_changes(&before, &after);
        for (name, props) in &content {
            replace_props(&mut m, name, props.clone());
        }
        let comps_changed = before.component().components != after.component().components;
        if comps_changed {
            m.component_mut().components = after.component().components.clone();
        }

        // 2. Timing of the series.
        let old_occ = before.anchor();
        let new_occ = after.anchor();
        let shift = |t: &IcalTime| match (&old_occ, &new_occ) {
            (Some(o), Some(n)) => shift_like(t, o, n),
            _ => t.clone(),
        };
        let times_changed = before.start() != after.start() || before.end() != after.end();
        let anchor_moved = old_occ != new_occ;
        let old_duration = old_master.occurrence_duration();
        let new_duration = after.occurrence_duration();
        if times_changed {
            retime_series(&mut m, &old_master, &after, &shift);
        }

        // 3. Recurrence rule.
        let user_rule = after.rrule();
        let rule_changed = before.rrule() != user_rule;
        if rule_changed {
            m.set_rrule(user_rule.as_ref());
            if user_rule.is_none() {
                m.component_mut().remove_properties("EXDATE");
                m.component_mut().remove_properties("RDATE");
            }
        } else if anchor_moved {
            if let Some(mut rule) = m.rrule() {
                if let (Some(o), Some(n)) = (&old_occ, &new_occ) {
                    shift_rule_days(&mut rule, (n.date() - o.date()).num_days());
                }
                if let (Some(until), Some(new_anchor)) = (rule.until(), m.anchor()) {
                    let until = shift(&old_master.in_anchor_form(&until));
                    rule.set_until(until.to_utc(local_tz), &new_anchor, local_tz);
                }
                m.set_rrule(Some(&rule));
            }
            m.map_exdates(|t| shift(&old_master.in_anchor_form(t)));
            m.map_rdates(|t| shift(&old_master.in_anchor_form(t)));
        }
        m.touch();

        // 4. Overrides: follow the series and inherit uncustomised content.
        let mut out = self.clone();
        let keep_all = m.is_recurring();
        let mut probe = m.clone(); // the series without EXDATEs, to test membership
        probe.component_mut().remove_properties("EXDATE");
        let mut drop = BTreeSet::new();
        for (i, item) in out.items.iter_mut().enumerate() {
            let Some(old_rid) = item.recurrence_id() else {
                continue;
            };
            if !keep_all {
                drop.insert(i);
                continue;
            }
            // The occurrence being edited takes the change even where it was customised.
            let edited =
                old_master.in_anchor_form(&old_rid).recurrence_key() == rid.recurrence_key();
            let mut changed = false;
            for (name, props) in &content {
                let mine: Vec<&Property> = item.component().properties_named(name).collect();
                let masters: Vec<&Property> =
                    old_master.component().properties_named(name).collect();
                if edited || mine == masters {
                    replace_props(item, name, props.clone());
                    changed = true;
                }
            }
            if comps_changed
                && (edited || item.component().components == old_master.component().components)
            {
                item.component_mut().components = m.component().components.clone();
                changed = true;
            }
            if anchor_moved {
                let old_rid_form = old_master.in_anchor_form(&old_rid);
                let new_rid = m.in_anchor_form(&shift(&old_rid_form));
                let was_moved = item
                    .anchor()
                    .is_none_or(|a| old_master.in_anchor_form(&a) != old_rid_form);
                if !was_moved {
                    let own_duration = item.occurrence_duration();
                    let duration = if own_duration == old_duration {
                        new_duration
                    } else {
                        own_duration
                    };
                    retime_to(item, &new_rid, duration);
                }
                item.set_recurrence_id(Some(new_rid));
                changed = true;
            }
            if (rule_changed || anchor_moved)
                && !expand::is_instance(&probe, &item.recurrence_id().unwrap(), local_tz)
            {
                drop.insert(i);
                continue;
            }
            if changed {
                item.touch();
            }
        }
        if rule_changed && keep_all {
            m.retain_exdates(|e| expand::is_instance(&probe, e, local_tz));
        }
        out.items[mi] = m;
        let mut i = 0;
        out.items.retain(|_| {
            i += 1;
            !drop.contains(&(i - 1))
        });
        Ok(out)
    }

    /// Split a series before `rid`: the head keeps the UID and ends just before `rid`;
    /// the tail gets a new UID and starts at `rid`.
    fn split_at(&self, rid: &IcalTime, local_tz: Tz) -> Result<(Self, Self), EditError> {
        let master = self.master().expect("caller checked for a master");
        let rid = master.in_anchor_form(rid);
        let anchor = master.anchor().expect("recurring items have an anchor");
        let before_count = expand::count_before(master, &rid, local_tz)?;
        let key = rid.recurrence_key();
        let is_before = |t: &IcalTime| master.in_anchor_form(t).recurrence_key() < key;

        // Head: the original series, truncated.
        let mut head = self.clone();
        {
            let m = head.master_mut().unwrap();
            if let Some(mut rule) = m.rrule() {
                if rule.count().is_some() {
                    rule.set("COUNT", before_count.max(1).to_string());
                } else {
                    let last = rid.to_utc(local_tz) - Duration::seconds(1);
                    rule.set_until(last, &anchor, local_tz);
                }
                m.set_rrule(Some(&rule));
            }
            m.retain_rdates(&is_before);
            m.retain_exdates(&is_before);
            m.touch();
        }
        head.items
            .retain(|i| i.recurrence_id().is_none_or(|r| is_before(&r)));

        // Tail: a new series from `rid` on.
        let mut tail = self.clone();
        {
            let m = tail.master_mut().unwrap();
            retime(m, master, &rid);
            if let Some(mut rule) = m.rrule()
                && let Some(count) = rule.count()
            {
                rule.set(
                    "COUNT",
                    count.saturating_sub(before_count as u32).max(1).to_string(),
                );
                m.set_rrule(Some(&rule));
            }
            m.retain_rdates(|t| !is_before(t));
            m.retain_exdates(|t| !is_before(t));
            m.component_mut()
                .set_property(Property::new("SEQUENCE", "0"));
        }
        tail.items
            .retain(|i| i.recurrence_id().is_none_or(|r| !is_before(&r)));
        tail.set_uid(&uuid::Uuid::new_v4().to_string());
        Ok((head, tail))
    }
}

/// Move `item` so that its anchor is `to`, keeping its occurrence length.
fn retime(item: &mut Item, master: &Item, to: &IcalTime) {
    retime_to(item, to, master.occurrence_duration());
}

fn retime_to(item: &mut Item, to: &IcalTime, duration: Option<crate::ical::IcalDuration>) {
    let has_start = item.start().is_some();
    let has_explicit_end = ["DTEND", "DUE"]
        .iter()
        .any(|p| item.component().property(p).is_some());
    if has_start {
        item.set_start(Some(to.clone()));
        if has_explicit_end && let Some(d) = duration {
            let end = to.add(&d);
            let name = if item.kind() == crate::ItemKind::Todo {
                "DUE"
            } else {
                "DTEND"
            };
            item.component_mut().set_property(end.to_property(name));
        }
    } else {
        item.set_due(Some(to.clone()));
    }
}

/// Apply the occurrence's new start/end (from `after`) to the series master `m`.
fn retime_series(
    m: &mut Item,
    old_master: &Item,
    after: &Item,
    shift: &dyn Fn(&IcalTime) -> IcalTime,
) {
    match (old_master.start(), after.start()) {
        (Some(ms), Some(_)) => m.set_start(Some(shift(&ms))),
        (None, Some(s)) => m.set_start(Some(s)),
        (Some(_), None) => m.set_start(None),
        (None, None) => {
            // A todo anchored on DUE.
            if let Some(d) = old_master.due() {
                m.set_due(Some(shift(&d)));
            } else {
                m.set_due(after.due());
            }
            return;
        }
    }
    let after_c = after.component();
    let has_end = ["DTEND", "DUE", "DURATION"]
        .iter()
        .any(|p| after_c.property(p).is_some());
    let (Some(start), true) = (m.start(), has_end) else {
        for p in ["DTEND", "DUE", "DURATION"] {
            m.component_mut().remove_properties(p);
        }
        return;
    };
    let Some(duration) = after.occurrence_duration() else {
        return;
    };
    if old_master.component().property("DURATION").is_some()
        && after_c.property("DURATION").is_some()
    {
        m.component_mut()
            .set_property(Property::new("DURATION", duration.to_string()));
    } else {
        m.set_end(Some(start.add(&duration)));
    }
}

/// Move `t` the way the occurrence moved from `old` to `new`.
///
/// Within one frame (same TZID, both all-day, …) this is a wall-clock shift. When the
/// frame changes (e.g. all-day → timed, or a new zone) the result takes `new`'s form
/// and time of day on `t`'s date shifted by the same number of days.
fn shift_like(t: &IcalTime, old: &IcalTime, new: &IcalTime) -> IcalTime {
    if old == new {
        return t.clone();
    }
    if t.same_frame(old) && old.same_frame(new) {
        let delta = new.naive_local() - old.naive_local();
        return t.with_naive_local(t.naive_local() + delta);
    }
    let days = (new.date() - old.date()).num_days();
    let date = t.date() + Duration::days(days);
    match new {
        IcalTime::Date(_) => IcalTime::Date(date),
        _ => new.with_naive_local(date.and_time(new.naive_local().time())),
    }
}

/// Keep weekday / month-day rules in step when a series moves by whole days, so that
/// "every Monday" moved to Tuesday becomes "every Tuesday".
fn shift_rule_days(rule: &mut RecurRule, days: i64) {
    if days == 0 {
        return;
    }
    if let Some(byday) = rule.get("BYDAY").map(str::to_string)
        && days.abs() < 7
    {
        let shifted: Option<Vec<String>> = byday
            .split(',')
            .map(|d| {
                let d = d.trim();
                let (ord, wd) = d.split_at(d.len().checked_sub(2)?);
                let wd = shift_weekday(wd, days)?;
                Some(format!("{ord}{wd}"))
            })
            .collect();
        if let Some(s) = shifted {
            rule.set("BYDAY", s.join(","));
        }
    }
    if let Some(bmd) = rule.get("BYMONTHDAY").map(str::to_string) {
        let shifted: Option<Vec<String>> = bmd
            .split(',')
            .map(|v| {
                let n: i64 = v.trim().parse().ok()?;
                let m = n + days;
                (n > 0 && (1..=31).contains(&m)).then(|| m.to_string())
            })
            .collect();
        if let Some(s) = shifted {
            rule.set("BYMONTHDAY", s.join(","));
        }
    }
}

fn shift_weekday(code: &str, days: i64) -> Option<&'static str> {
    const CODES: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
    let idx = CODES.iter().position(|c| c.eq_ignore_ascii_case(code))?;
    let wd = Weekday::try_from(idx as u8).ok()?;
    let n = (wd.num_days_from_monday() as i64 + days).rem_euclid(7);
    Some(CODES[n as usize])
}

/// Properties (other than timing and bookkeeping) whose values differ.
fn content_changes(before: &Item, after: &Item) -> Vec<(String, Vec<Property>)> {
    let mut names: Vec<String> = Vec::new();
    for p in before
        .component()
        .properties
        .iter()
        .chain(&after.component().properties)
    {
        let n = p.name.as_str();
        if TIMING_PROPS.contains(&n) || META_PROPS.contains(&n) || names.iter().any(|x| x == n) {
            continue;
        }
        names.push(n.to_string());
    }
    names
        .into_iter()
        .filter_map(|name| {
            let b: Vec<&Property> = before.component().properties_named(&name).collect();
            let a: Vec<Property> = after.component().properties_named(&name).cloned().collect();
            (b.into_iter().ne(a.iter())).then_some((name, a))
        })
        .collect()
}

/// Replace all properties called `name` with `props`, at the first one's position.
fn replace_props(item: &mut Item, name: &str, props: Vec<Property>) {
    let c = item.component_mut();
    let pos = c.properties.iter().position(|p| p.name == name);
    c.remove_properties(name);
    let at = pos.unwrap_or(c.properties.len()).min(c.properties.len());
    c.properties.splice(at..at, props);
}

/// A finite series whose every instance is excluded.
fn series_is_empty(master: &Item, local_tz: Tz) -> bool {
    let finite = master
        .rrule()
        .is_none_or(|r| r.count().is_some() || r.until().is_some());
    if !finite {
        return false;
    }
    let Some(anchor) = master.anchor() else {
        return false;
    };
    let start = anchor.to_utc(local_tz) - Duration::days(2);
    let end = start + Duration::days(366 * 200);
    expand::instances(master, start, end, local_tz).is_ok_and(|v| v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }
    fn utc(s: &str) -> DateTime<Utc> {
        dt(s).and_utc()
    }
    fn berlin(s: &str) -> IcalTime {
        IcalTime::zoned(dt(s), Tz::Europe__Berlin)
    }
    fn starts(obj: &CalendarObject) -> Vec<String> {
        obj.occurrences(utc("2026-01-01 00:00"), utc("2026-03-01 00:00"), Tz::UTC)
            .unwrap()
            .iter()
            .map(|o| {
                let s = o.start.as_ref().unwrap();
                format!(
                    "{} {}",
                    s.naive_local().format("%m-%d %H:%M"),
                    obj.items[o.item_index].summary().unwrap_or_default()
                )
            })
            .collect()
    }

    /// Weekly on Mondays 09:00–10:00 Berlin, 5 times from 5 Jan 2026.
    fn weekly() -> CalendarObject {
        let mut ev = Item::new_event(
            "Sync",
            berlin("2026-01-05 09:00"),
            berlin("2026-01-05 10:00"),
        );
        ev.set_rrule(Some(&RecurRule::parse("FREQ=WEEKLY;BYDAY=MO;COUNT=5")));
        ev.component_mut()
            .add_property(Property::new("X-KEEP", "yes"));
        CalendarObject::new(ev)
    }

    #[test]
    fn this_occurrence_creates_override() {
        let obj = weekly();
        let rid = berlin("2026-01-12 09:00");
        let out = obj
            .edit(Some(&rid), EditScope::ThisOccurrence, Tz::UTC, |it| {
                it.set_summary(Some("Moved sync"));
                it.set_start(Some(berlin("2026-01-13 14:00")));
                it.set_end(Some(berlin("2026-01-13 15:00")));
            })
            .unwrap();
        let obj2 = out.updated.unwrap();
        assert!(out.created.is_none());
        assert_eq!(obj2.items.len(), 2);
        let ov = obj2.override_for(&rid).unwrap();
        assert!(ov.rrule().is_none());
        assert_eq!(ov.component().property("X-KEEP").unwrap().value, "yes");
        assert_eq!(
            starts(&obj2),
            [
                "01-05 09:00 Sync",
                "01-13 14:00 Moved sync",
                "01-19 09:00 Sync",
                "01-26 09:00 Sync",
                "02-02 09:00 Sync"
            ]
        );
        // Editing the same occurrence again updates the override in place.
        let again = obj2
            .edit(Some(&rid), EditScope::ThisOccurrence, Tz::UTC, |it| {
                it.set_location(Some("Room 1"))
            })
            .unwrap()
            .updated
            .unwrap();
        assert_eq!(again.items.len(), 2);
        let ov = again.override_for(&rid).unwrap();
        assert_eq!(ov.location().as_deref(), Some("Room 1"));
        assert_eq!(ov.summary().as_deref(), Some("Moved sync"));
        assert!(
            obj.edit(
                Some(&berlin("2026-01-13 09:00")),
                EditScope::ThisOccurrence,
                Tz::UTC,
                |_| {}
            )
            .is_err()
        );
    }

    #[test]
    fn all_occurrences_moves_series_and_overrides() {
        let obj = weekly()
            .edit(
                Some(&berlin("2026-01-19 09:00")),
                EditScope::ThisOccurrence,
                Tz::UTC,
                |it| it.set_location(Some("Elsewhere")),
            )
            .unwrap()
            .updated
            .unwrap()
            .delete(
                Some(&berlin("2026-01-26 09:00")),
                EditScope::ThisOccurrence,
                Tz::UTC,
            )
            .unwrap()
            .updated
            .unwrap();

        // Drag the 12 Jan occurrence to Tuesday 11:00 for all occurrences.
        let out = obj
            .edit(
                Some(&berlin("2026-01-12 09:00")),
                EditScope::AllOccurrences,
                Tz::UTC,
                |it| {
                    it.set_summary(Some("Tuesday sync"));
                    it.set_start(Some(berlin("2026-01-13 11:00")));
                    it.set_end(Some(berlin("2026-01-13 12:30")));
                },
            )
            .unwrap()
            .updated
            .unwrap();
        let m = out.master().unwrap();
        assert_eq!(m.start(), Some(berlin("2026-01-06 11:00")));
        assert_eq!(m.end(), Some(berlin("2026-01-06 12:30")));
        assert_eq!(m.rrule().unwrap().get("BYDAY"), Some("TU"));
        assert_eq!(m.exdates(), vec![berlin("2026-01-27 11:00")]);
        assert_eq!(m.sequence(), 2);
        let ov = out
            .override_for(&berlin("2026-01-20 11:00"))
            .expect("override followed");
        assert_eq!(ov.start(), Some(berlin("2026-01-20 11:00")));
        assert_eq!(ov.end(), Some(berlin("2026-01-20 12:30")));
        assert_eq!(
            ov.summary().as_deref(),
            Some("Tuesday sync"),
            "uncustomised field follows"
        );
        assert_eq!(ov.location().as_deref(), Some("Elsewhere"));
        assert_eq!(
            starts(&out),
            [
                "01-06 11:00 Tuesday sync",
                "01-13 11:00 Tuesday sync",
                "01-20 11:00 Tuesday sync",
                "02-03 11:00 Tuesday sync"
            ]
        );
    }

    #[test]
    fn all_occurrences_renames_the_customised_one_it_was_edited_from() {
        let rid = berlin("2026-01-19 09:00");
        let rename = |obj: CalendarObject, scope, title: &str| {
            obj.edit(Some(&rid), scope, Tz::UTC, |it| it.set_summary(Some(title)))
                .unwrap()
                .updated
                .unwrap()
        };
        let obj = rename(weekly(), EditScope::ThisOccurrence, "Special");
        let out = rename(obj, EditScope::AllOccurrences, "Renamed");
        assert_eq!(
            starts(&out),
            [
                "01-05 09:00 Renamed",
                "01-12 09:00 Renamed",
                "01-19 09:00 Renamed",
                "01-26 09:00 Renamed",
                "02-02 09:00 Renamed"
            ]
        );
    }

    #[test]
    fn all_occurrences_keeps_customised_override_content() {
        let obj = weekly()
            .edit(
                Some(&berlin("2026-01-19 09:00")),
                EditScope::ThisOccurrence,
                Tz::UTC,
                |it| it.set_summary(Some("Special")),
            )
            .unwrap()
            .updated
            .unwrap();
        let out = obj
            .edit(None, EditScope::AllOccurrences, Tz::UTC, |it| {
                it.set_summary(Some("Renamed"))
            })
            .unwrap()
            .updated
            .unwrap();
        assert_eq!(
            starts(&out),
            [
                "01-05 09:00 Renamed",
                "01-12 09:00 Renamed",
                "01-19 09:00 Special",
                "01-26 09:00 Renamed",
                "02-02 09:00 Renamed"
            ]
        );
    }

    #[test]
    fn this_and_following_splits_series() {
        let obj = weekly();
        let out = obj
            .edit(
                Some(&berlin("2026-01-19 09:00")),
                EditScope::ThisAndFollowing,
                Tz::UTC,
                |it| {
                    it.set_summary(Some("New format"));
                    it.set_start(Some(berlin("2026-01-19 10:00")));
                    it.set_end(Some(berlin("2026-01-19 11:00")));
                },
            )
            .unwrap();
        let head = out.updated.unwrap();
        let tail = out.created.unwrap();
        assert_eq!(head.master().unwrap().rrule().unwrap().count(), Some(2));
        assert_eq!(tail.master().unwrap().rrule().unwrap().count(), Some(3));
        assert_ne!(head.uid(), tail.uid());
        assert_eq!(starts(&head), ["01-05 09:00 Sync", "01-12 09:00 Sync"]);
        assert_eq!(
            starts(&tail),
            [
                "01-19 10:00 New format",
                "01-26 10:00 New format",
                "02-02 10:00 New format"
            ]
        );
    }

    #[test]
    fn this_and_following_with_until_and_overrides() {
        let mut ev = Item::new_event(
            "Daily",
            berlin("2026-01-05 09:00"),
            berlin("2026-01-05 09:15"),
        );
        ev.set_rrule(Some(&RecurRule::parse("FREQ=DAILY")));
        let obj = CalendarObject::new(ev)
            .edit(
                Some(&berlin("2026-01-06 09:00")),
                EditScope::ThisOccurrence,
                Tz::UTC,
                |it| it.set_summary(Some("early")),
            )
            .unwrap()
            .updated
            .unwrap()
            .edit(
                Some(&berlin("2026-01-09 09:00")),
                EditScope::ThisOccurrence,
                Tz::UTC,
                |it| it.set_summary(Some("late")),
            )
            .unwrap()
            .updated
            .unwrap();
        let out = obj
            .edit(
                Some(&berlin("2026-01-08 09:00")),
                EditScope::ThisAndFollowing,
                Tz::UTC,
                |it| it.set_location(Some("Online")),
            )
            .unwrap();
        let head = out.updated.unwrap();
        let tail = out.created.unwrap();
        // 08:00Z is 09:00 Berlin on 8 Jan; UNTIL is one second before, in UTC.
        assert_eq!(
            head.master().unwrap().rrule().unwrap().get("UNTIL"),
            Some("20260108T075959Z")
        );
        assert_eq!(head.items.len(), 2);
        assert_eq!(tail.items.len(), 2);
        assert_eq!(
            tail.overrides().next().unwrap().summary().as_deref(),
            Some("late")
        );
        assert_eq!(tail.overrides().next().unwrap().uid(), tail.uid());
        assert_eq!(tail.master().unwrap().location().as_deref(), Some("Online"));
        assert_eq!(starts(&head).len(), 3);
    }

    #[test]
    fn changing_and_removing_the_rule() {
        let obj = weekly()
            .edit(
                Some(&berlin("2026-01-12 09:00")),
                EditScope::ThisOccurrence,
                Tz::UTC,
                |it| it.set_summary(Some("x")),
            )
            .unwrap()
            .updated
            .unwrap();
        // Every two weeks: the 12 Jan override no longer belongs to the series.
        let out = obj
            .edit(None, EditScope::AllOccurrences, Tz::UTC, |it| {
                it.set_rrule(Some(&RecurRule::parse("FREQ=WEEKLY;INTERVAL=2;COUNT=3")))
            })
            .unwrap()
            .updated
            .unwrap();
        assert_eq!(out.items.len(), 1);
        assert_eq!(
            starts(&out),
            ["01-05 09:00 Sync", "01-19 09:00 Sync", "02-02 09:00 Sync"]
        );
        let single = out
            .edit(None, EditScope::AllOccurrences, Tz::UTC, |it| {
                it.set_rrule(None)
            })
            .unwrap()
            .updated
            .unwrap();
        assert_eq!(starts(&single), ["01-05 09:00 Sync"]);
    }

    #[test]
    fn deleting() {
        let obj = weekly();
        let rid = berlin("2026-01-12 09:00");
        let one = obj
            .delete(Some(&rid), EditScope::ThisOccurrence, Tz::UTC)
            .unwrap();
        assert_eq!(starts(one.updated.as_ref().unwrap()).len(), 4);
        let following = obj
            .delete(Some(&rid), EditScope::ThisAndFollowing, Tz::UTC)
            .unwrap();
        assert_eq!(
            starts(following.updated.as_ref().unwrap()),
            ["01-05 09:00 Sync"]
        );
        assert!(
            obj.delete(Some(&rid), EditScope::AllOccurrences, Tz::UTC)
                .unwrap()
                .updated
                .is_none()
        );
        assert!(
            obj.delete(
                Some(&berlin("2026-01-05 09:00")),
                EditScope::ThisAndFollowing,
                Tz::UTC
            )
            .unwrap()
            .updated
            .is_none()
        );

        // Removing the last remaining instance deletes the resource.
        let mut ev = Item::new_event(
            "Twice",
            berlin("2026-01-05 09:00"),
            berlin("2026-01-05 10:00"),
        );
        ev.set_rrule(Some(&RecurRule::parse("FREQ=DAILY;COUNT=2")));
        let two = CalendarObject::new(ev);
        let one_left = two
            .delete(
                Some(&berlin("2026-01-05 09:00")),
                EditScope::ThisOccurrence,
                Tz::UTC,
            )
            .unwrap()
            .updated
            .unwrap();
        assert!(
            one_left
                .delete(
                    Some(&berlin("2026-01-06 09:00")),
                    EditScope::ThisOccurrence,
                    Tz::UTC
                )
                .unwrap()
                .updated
                .is_none()
        );
    }

    #[test]
    fn all_day_series_becomes_timed() {
        let d = |m, day| NaiveDate::from_ymd_opt(2026, m, day).unwrap();
        let mut ev = Item::new_all_day_event("Gym", d(1, 5), d(1, 5));
        ev.set_rrule(Some(&RecurRule::parse("FREQ=DAILY;UNTIL=20260110")));
        let obj = CalendarObject::new(ev);
        let out = obj
            .edit(
                Some(&IcalTime::Date(d(1, 7))),
                EditScope::AllOccurrences,
                Tz::UTC,
                |it| {
                    it.set_start(Some(berlin("2026-01-07 18:00")));
                    it.set_end(Some(berlin("2026-01-07 19:00")));
                },
            )
            .unwrap()
            .updated
            .unwrap();
        let m = out.master().unwrap();
        assert_eq!(m.start(), Some(berlin("2026-01-05 18:00")));
        assert_eq!(m.end(), Some(berlin("2026-01-05 19:00")));
        assert_eq!(m.rrule().unwrap().get("UNTIL"), Some("20260110T170000Z"));
        assert_eq!(starts(&out).len(), 6);
        assert_eq!(
            out.timezones.len(),
            1,
            "VTIMEZONE generated for the new TZID"
        );
    }

    #[test]
    fn this_and_following_all_day_until_is_a_date() {
        let d = |m, day| NaiveDate::from_ymd_opt(2026, m, day).unwrap();
        let mut ev = Item::new_all_day_event("Trash day", d(1, 1), d(1, 1));
        ev.set_rrule(Some(&RecurRule::parse("FREQ=WEEKLY")));
        let out = CalendarObject::new(ev)
            .edit(
                Some(&IcalTime::Date(d(1, 15))),
                EditScope::ThisAndFollowing,
                Tz::Asia__Tokyo,
                |it| it.set_summary(Some("Recycling")),
            )
            .unwrap();
        let head = out.updated.unwrap();
        assert_eq!(
            head.master().unwrap().rrule().unwrap().get("UNTIL"),
            Some("20260114")
        );
        assert_eq!(
            out.created.unwrap().master().unwrap().start(),
            Some(IcalTime::Date(d(1, 15)))
        );
    }

    #[test]
    fn recurring_todo_completion_per_occurrence() {
        let mut todo = Item::new_todo("Water plants");
        todo.set_due(Some(IcalTime::Date(
            NaiveDate::from_ymd_opt(2026, 1, 3).unwrap(),
        )));
        todo.set_rrule(Some(&RecurRule::parse("FREQ=WEEKLY")));
        let obj = CalendarObject::new(todo);
        let rid = IcalTime::Date(NaiveDate::from_ymd_opt(2026, 1, 10).unwrap());
        let out = obj
            .edit(Some(&rid), EditScope::ThisOccurrence, Tz::UTC, |t| {
                t.set_completed(true)
            })
            .unwrap()
            .updated
            .unwrap();
        assert!(out.override_for(&rid).unwrap().is_completed());
        assert!(!out.master().unwrap().is_completed());
    }

    #[test]
    fn non_recurring_edit_bumps_sequence_only_on_change() {
        let obj = CalendarObject::new(Item::new_event(
            "a",
            berlin("2026-01-05 09:00"),
            berlin("2026-01-05 10:00"),
        ));
        let same = obj
            .edit(None, EditScope::AllOccurrences, Tz::UTC, |_| {})
            .unwrap()
            .updated
            .unwrap();
        assert_eq!(same.items[0].sequence(), 0);
        let changed = obj
            .edit(None, EditScope::ThisOccurrence, Tz::UTC, |it| {
                it.set_summary(Some("b"))
            })
            .unwrap()
            .updated
            .unwrap();
        assert_eq!(changed.items[0].sequence(), 1);
    }
}
