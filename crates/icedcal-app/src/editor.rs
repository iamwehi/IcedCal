//! The event and task form: a working copy of one event or task that is handed back
//! on Save. A task has a due date (or none) where an event has a start and an end.

use std::fmt;

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime};
use chrono_tz::Tz;
use iced::widget::{
    Id, button, column, container, pick_list, row, scrollable, space, text_editor, text_input,
};
use iced::{Alignment, Element, Length, Padding};
use icedcal_core::{Alarm, ItemKind, Related};

use crate::dates::{
    WD_LETTER, WD_LONG, add_days, add_months, at_minutes, day_diff, first_of_month, fmt_date,
    fmt_minutes, minutes_of, parse_time, start_of_day, wd,
};
use crate::reminders::{Defaults, Reminder, Unit, days_phrase};
use crate::rules::{Freq, MonthMode, Preset, Rule, position_in_month};
use crate::store::{Calendar, Instance};
use crate::style::{self, Btn, c, icon, styled, weighted};
use crate::theme::{Palette, radius, text as ts};
use crate::widgets;

pub const TITLE_ID: &str = "editor-title";

/// The repeat rule being edited.
#[derive(Clone, Debug, PartialEq)]
pub enum RuleState {
    None,
    Rule(Rule),
    /// A rule the editor cannot show, kept exactly as it is unless replaced.
    Kept(String),
}

impl RuleState {
    pub fn rule(&self) -> Option<&Rule> {
        match self {
            RuleState::Rule(r) => Some(r),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateTarget {
    Start,
    End,
    Until,
}

/// One reminder in the form, with the alarm it came from.
pub struct ReminderRow {
    pub value: Reminder,
    original: Option<Alarm>,
    amount_text: String,
    time_text: String,
}

/// Most reminders one event takes in the form.
const MAX_REMINDERS: usize = 8;

/// The longest event, in hours, that an end time before the start makes by moving to
/// the next day: 22:00 to 01:00 runs overnight, 20:00 to 19:00 is a mistake.
const MAX_OVERNIGHT: i64 = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ends {
    Never,
    Until,
    Count,
}

pub struct Editor {
    pub kind: ItemKind,
    /// The occurrence being edited; `None` for a new event or task.
    pub target: Option<Instance>,
    pub title: String,
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub all_day: bool,
    pub rule: RuleState,
    pub original_rule: RuleState,
    pub calendar: String,
    pub location: String,
    pub description: text_editor::Content,
    custom: bool,
    from_text: String,
    to_text: String,
    /// Typed in since the last commit. A field that was not follows the other one.
    from_edited: bool,
    to_edited: bool,
    /// The last commit found a typed time it could not read.
    unread: bool,
    /// The end is on the next day because of its time, not because that day was picked.
    overnight: bool,
    interval_text: String,
    count_text: String,
    open_date: Option<DateTarget>,
    picker_month: NaiveDate,
    pub h24: bool,
    pub reminders: Vec<ReminderRow>,
    original_alarms: Vec<Alarm>,
    defaults: Defaults,
    tz: Tz,
    /// Tasks: has a due date, which `start` holds (and `end` repeats).
    pub dated: bool,
    /// Tasks: 1 (highest) to 9.
    pub priority: Option<u8>,
}

/// What a task brings to the form.
pub struct TaskSetup {
    pub dated: bool,
    pub priority: Option<u8>,
}

#[derive(Debug, Clone)]
pub enum EditorMsg {
    Title(String),
    ToggleDate(DateTarget),
    PickerMonth(i32),
    PickDate(NaiveDate),
    FromText(String),
    ToText(String),
    CommitTimes,
    AllDay(bool),
    Repeat(RepeatChoice),
    Calendar(CalChoice),
    Location(String),
    Description(text_editor::Action),
    Interval(String),
    Freq(FreqChoice),
    Weekday(usize),
    MonthMode(MonthMode),
    Ends(Ends),
    Count(String),
    AddReminder,
    RemoveReminder(usize),
    ReminderAmount(usize, String),
    ReminderUnit(usize, UnitChoice),
    ReminderDays(usize, DayChoice),
    ReminderTime(usize, String),
    Dated(bool),
    Priority(PriorityChoice),
    Save,
    Cancel,
    Delete,
}

/// What the app should do after an editor message.
pub enum Outcome {
    None,
    Save,
    Cancel,
    Delete,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RepeatChoice {
    preset: Option<Preset>,
    label: String,
}

impl fmt::Display for RepeatChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CalChoice {
    id: String,
    name: String,
}

impl fmt::Display for CalChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FreqChoice {
    freq: Freq,
    plural: bool,
}

impl fmt::Display for FreqChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.freq.unit(self.plural))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnitChoice {
    unit: Unit,
    amount: u32,
}

impl fmt::Display for UnitChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} before", self.unit.word(self.amount))
    }
}

/// How many days before an all-day event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DayChoice(u32);

/// A task's priority in the form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PriorityChoice(pub Option<u8>);

impl fmt::Display for PriorityChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(priority_word(self.0))
    }
}

/// RFC 5545's three levels: 1–4 high, 5 medium, 6–9 low.
pub fn priority_word(p: Option<u8>) -> &'static str {
    match p {
        None | Some(0) => "None",
        Some(1..=4) => "High",
        Some(5) => "Medium",
        Some(_) => "Low",
    }
}

impl fmt::Display for DayChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&days_phrase(self.0))
    }
}

/// The alarms of an event as the form starts, and how new ones are made.
pub struct ReminderSetup {
    pub alarms: Vec<Alarm>,
    pub defaults: Defaults,
    pub tz: Tz,
}

impl Editor {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        target: Option<Instance>,
        title: String,
        start: NaiveDateTime,
        end: NaiveDateTime,
        all_day: bool,
        rule: RuleState,
        calendar: String,
        location: String,
        description: &str,
        h24: bool,
        reminders: ReminderSetup,
        task: Option<TaskSetup>,
    ) -> Self {
        let kind = if task.is_some() {
            ItemKind::Todo
        } else {
            ItemKind::Event
        };
        let edge = edge_of(kind);
        let custom = match &rule {
            RuleState::Rule(r) => Preset::of(Some(r), start.date()) == Preset::Custom,
            _ => false,
        };
        let mut e = Editor {
            kind,
            target,
            title,
            start,
            end,
            all_day,
            original_rule: rule.clone(),
            rule,
            calendar,
            location,
            description: text_editor::Content::with_text(description),
            custom,
            from_text: String::new(),
            to_text: String::new(),
            from_edited: false,
            to_edited: false,
            unread: false,
            overnight: !all_day
                && end.date() > start.date()
                && end - start <= Duration::hours(MAX_OVERNIGHT),
            interval_text: String::new(),
            count_text: String::new(),
            open_date: None,
            picker_month: first_of_month(start.date()),
            h24,
            reminders: reminders
                .alarms
                .iter()
                .map(|a| ReminderRow {
                    value: Reminder::from_alarm(a, all_day, edge),
                    original: Some(a.clone()),
                    amount_text: String::new(),
                    time_text: String::new(),
                })
                .collect(),
            original_alarms: reminders.alarms,
            defaults: reminders.defaults,
            tz: reminders.tz,
            dated: task.as_ref().is_none_or(|t| t.dated),
            priority: task.and_then(|t| t.priority),
        };
        e.sync_texts();
        e
    }

    pub fn is_new(&self) -> bool {
        self.target.is_none()
    }

    pub fn is_task(&self) -> bool {
        self.kind == ItemKind::Todo
    }

    /// What reminders count from: an event's start, a task's due time.
    fn edge(&self) -> Related {
        edge_of(self.kind)
    }

    /// Tasks: the due time, if it has one.
    pub fn due(&self) -> Option<NaiveDateTime> {
        self.dated.then_some(self.start)
    }

    /// The range ends before it starts and cannot be saved.
    pub fn is_bad(&self) -> bool {
        if self.is_task() {
            false
        } else if self.all_day {
            self.end <= self.start
        } else {
            self.end < self.start
        }
    }

    /// Whether to show the range as bad and hold Save back: not once a time was typed
    /// since, as Save then reads it first.
    fn shows_bad(&self) -> bool {
        self.is_bad() && !self.from_edited && !self.to_edited
    }

    pub fn rule_changed(&self) -> bool {
        self.rule != self.original_rule
    }

    /// The alarms as the form has them now.
    pub fn alarms(&self) -> Vec<Alarm> {
        self.reminders
            .iter()
            .map(|r| {
                r.value
                    .to_alarm(r.original.as_ref(), self.all_day, self.edge())
            })
            .collect()
    }

    /// The alarms, if the form changed them.
    pub fn changed_alarms(&self) -> Option<Vec<Alarm>> {
        let now = self.alarms();
        (now != self.original_alarms).then_some(now)
    }

    /// A reminder to add: the default if it is not there yet, else the first common
    /// one that is not.
    fn next_reminder(&self) -> Reminder {
        let defaults = if self.is_task() {
            None
        } else {
            self.defaults.for_event(self.all_day).cloned()
        };
        let common: Vec<Reminder> = if self.is_task() && self.all_day {
            [0, 1]
                .map(|days| Reminder::DayAt {
                    days,
                    minutes: 9 * 60,
                })
                .to_vec()
        } else if self.is_task() {
            vec![
                Reminder::minutes_before(0),
                Reminder::minutes_before(15),
                Reminder::Before {
                    amount: 1,
                    unit: Unit::Hours,
                },
                Reminder::Before {
                    amount: 1,
                    unit: Unit::Days,
                },
            ]
        } else if self.all_day {
            [0, 1, 7]
                .map(|days| Reminder::DayAt {
                    days,
                    minutes: 9 * 60,
                })
                .to_vec()
        } else {
            vec![
                Reminder::minutes_before(15),
                Reminder::Before {
                    amount: 1,
                    unit: Unit::Hours,
                },
                Reminder::Before {
                    amount: 1,
                    unit: Unit::Days,
                },
                Reminder::minutes_before(0),
            ]
        };
        defaults
            .into_iter()
            .chain(common.iter().cloned())
            .find(|r| !self.reminders.iter().any(|row| row.value == *r))
            .unwrap_or_else(|| common[0].clone())
    }

    /// Reminders follow the switch to or from all day. In a new event, the default
    /// for one kind becomes the default for the other.
    fn convert_reminders(&mut self, all_day: bool) {
        let (old_default, new_default) = (
            self.defaults.for_event(!all_day).cloned(),
            self.defaults.for_event(all_day).cloned(),
        );
        let is_new = self.is_new() && !self.is_task();
        self.reminders.retain_mut(|row| {
            if is_new && old_default.as_ref() == Some(&row.value) {
                match &new_default {
                    Some(d) => row.value = d.clone(),
                    None => return false,
                }
            } else {
                row.value = row.value.for_all_day(all_day);
            }
            true
        });
    }

    pub fn description_text(&self) -> String {
        let t = self.description.text();
        t.strip_suffix('\n').unwrap_or(&t).to_string()
    }

    fn sync_texts(&mut self) {
        // A time still marked as typed could not be read; it stays to be mended.
        if !self.from_edited {
            self.from_text = fmt_minutes(minutes_of(self.start), self.h24);
        }
        if !self.to_edited {
            self.to_text = fmt_minutes(minutes_of(self.end), self.h24);
        }
        if let RuleState::Rule(r) = &self.rule {
            self.interval_text = r.interval.to_string();
            self.count_text = r.count.unwrap_or(10).to_string();
        }
        for row in &mut self.reminders {
            match &row.value {
                Reminder::Before { amount, .. } => row.amount_text = amount.to_string(),
                Reminder::DayAt { minutes, .. } => {
                    row.time_text = fmt_minutes(*minutes as i64, self.h24)
                }
                Reminder::Kept(_) => {}
            }
        }
    }

    fn last_day(&self) -> NaiveDate {
        if self.all_day {
            add_days(self.end.date(), -1).max(self.start.date())
        } else {
            self.end.date()
        }
    }

    /// The start and end once the start's time is `m`. The event keeps its length,
    /// unless it ends before it starts: then the end stays, so either time can mend it.
    fn with_start_time(&self, m: i64) -> (NaiveDateTime, NaiveDateTime) {
        let start = at_minutes(self.start.date(), m);
        let end = if self.is_bad() {
            self.end_for(start, minutes_of(self.end))
        } else {
            start + (self.end - self.start)
        };
        (start, end)
    }

    /// The end at `m` for an event from `start`: on the day it has, or overnight.
    fn end_for(&self, start: NaiveDateTime, m: i64) -> NaiveDateTime {
        let day = if self.overnight {
            start.date()
        } else {
            self.end.date()
        };
        let end = at_minutes(day, m);
        let next = end + Duration::days(1);
        if day == start.date() && end < start && next - start <= Duration::hours(MAX_OVERNIGHT) {
            next
        } else {
            end
        }
    }

    fn set_start_time(&mut self, m: i64) {
        let by_time = self.overnight || self.end.date() == self.start.date();
        (self.start, self.end) = self.with_start_time(m);
        self.overnight = by_time && self.end.date() > self.start.date();
    }

    fn set_end_time(&mut self, m: i64) {
        let by_time = self.overnight || self.end.date() == self.start.date();
        self.end = self.end_for(self.start, m);
        self.overnight = by_time && self.end.date() > self.start.date();
    }

    /// Forget what was typed in the time fields, which are going away.
    fn drop_typed_times(&mut self) {
        self.from_edited = false;
        self.to_edited = false;
        self.unread = false;
    }

    /// Turn typed times into values. An unreadable time stays in its field, and the
    /// form is not saved with it.
    fn commit_times(&mut self) {
        if !self.all_day {
            if self.from_edited
                && let Some(m) = parse_time(&self.from_text)
                && m != minutes_of(self.start)
            {
                self.set_start_time(m);
            }
            if self.is_task() {
                self.end = self.start;
            } else if self.to_edited
                && let Some(m) = parse_time(&self.to_text)
                && m != minutes_of(self.end)
            {
                self.set_end_time(m);
            }
        }
        self.from_edited &= parse_time(&self.from_text).is_none();
        self.to_edited &= parse_time(&self.to_text).is_none();
        self.unread = self.from_edited || self.to_edited;
        if let RuleState::Rule(r) = &mut self.rule {
            if let Ok(n) = self.interval_text.trim().parse::<u32>() {
                r.interval = n.clamp(1, 99);
            }
            if r.count.is_some()
                && let Ok(n) = self.count_text.trim().parse::<u32>()
            {
                r.count = Some(n.clamp(1, 999));
            }
        }
        self.sync_texts();
    }

    fn rule_mut(&mut self) -> Option<&mut Rule> {
        match &mut self.rule {
            RuleState::Rule(r) => Some(r),
            _ => None,
        }
    }

    pub fn update(&mut self, msg: EditorMsg) -> Outcome {
        if !matches!(
            msg,
            EditorMsg::FromText(_)
                | EditorMsg::ToText(_)
                | EditorMsg::Interval(_)
                | EditorMsg::Count(_)
                | EditorMsg::ReminderAmount(..)
                | EditorMsg::ReminderTime(..)
        ) {
            self.commit_times();
        }
        match msg {
            EditorMsg::Title(t) => self.title = t,
            EditorMsg::ToggleDate(t) => {
                self.open_date = if self.open_date == Some(t) {
                    None
                } else {
                    Some(t)
                };
                let d = match t {
                    DateTarget::Start => self.start.date(),
                    DateTarget::End => self.last_day(),
                    DateTarget::Until => self
                        .rule
                        .rule()
                        .and_then(|r| r.until)
                        .unwrap_or(self.start.date()),
                };
                self.picker_month = first_of_month(d);
            }
            EditorMsg::PickerMonth(n) => self.picker_month = add_months(self.picker_month, n),
            EditorMsg::PickDate(d) => {
                match self.open_date {
                    Some(DateTarget::Start) => {
                        let shift = Duration::days(day_diff(self.start.date(), d));
                        self.start += shift;
                        self.end += shift;
                    }
                    Some(DateTarget::End) => {
                        self.overnight = false;
                        self.end = if self.all_day {
                            start_of_day(add_days(d, 1))
                        } else {
                            at_minutes(d, minutes_of(self.end))
                        };
                    }
                    Some(DateTarget::Until) => {
                        if let Some(r) = self.rule_mut() {
                            r.until = Some(d);
                            r.count = None;
                        }
                    }
                    None => {}
                }
                self.open_date = None;
                self.sync_texts();
            }
            EditorMsg::FromText(t) => {
                // Show where the end goes, unless it was typed too.
                if !self.to_edited
                    && let Some(m) = parse_time(&t)
                {
                    self.to_text = fmt_minutes(minutes_of(self.with_start_time(m).1), self.h24);
                }
                self.from_text = t;
                self.from_edited = true;
            }
            EditorMsg::ToText(t) => {
                self.to_text = t;
                self.to_edited = true;
            }
            EditorMsg::CommitTimes => {}
            EditorMsg::AllDay(on) => {
                if on {
                    let last = if self.end > self.start {
                        (self.end - Duration::minutes(1)).date()
                    } else {
                        self.end.date()
                    };
                    self.start = start_of_day(self.start.date());
                    self.end = start_of_day(add_days(last.max(self.start.date()), 1));
                } else {
                    self.start = at_minutes(self.start.date(), 9 * 60);
                    self.end = self.start + Duration::hours(1);
                }
                if self.is_task() {
                    self.end = self.start;
                }
                if on != self.all_day {
                    self.convert_reminders(on);
                }
                self.all_day = on;
                self.overnight = false;
                self.drop_typed_times();
                self.sync_texts();
            }
            EditorMsg::Repeat(choice) => match choice.preset {
                None => {
                    self.custom = false;
                    self.rule = self.original_rule.clone();
                }
                Some(Preset::Custom) => {
                    self.custom = true;
                    if self.rule.rule().is_none() {
                        self.rule = RuleState::Rule(Rule::weekly(vec![wd(self.start.date())]));
                    }
                    self.sync_texts();
                }
                Some(p) => {
                    self.custom = false;
                    self.rule = p
                        .rule(self.start.date())
                        .map_or(RuleState::None, RuleState::Rule);
                    self.sync_texts();
                }
            },
            EditorMsg::Calendar(cal) => self.calendar = cal.id,
            EditorMsg::Location(l) => self.location = l,
            EditorMsg::Description(a) => self.description.perform(a),
            EditorMsg::Interval(t) => {
                self.interval_text = t.chars().filter(char::is_ascii_digit).take(2).collect();
                if let (Ok(n), Some(r)) = (self.interval_text.parse::<u32>(), self.rule_mut()) {
                    r.interval = n.clamp(1, 99);
                }
            }
            EditorMsg::Freq(f) => {
                let start = self.start.date();
                if let Some(r) = self.rule_mut() {
                    r.freq = f.freq;
                    if f.freq == Freq::Weekly && r.by_day.is_empty() {
                        r.by_day = vec![wd(start)];
                    }
                }
            }
            EditorMsg::Weekday(i) => {
                let start = self.start.date();
                if let Some(r) = self.rule_mut() {
                    let mut days = r.days(start);
                    if let Some(pos) = days.iter().position(|d| *d == i) {
                        if days.len() > 1 {
                            days.remove(pos);
                        }
                    } else {
                        days.push(i);
                        days.sort_unstable();
                    }
                    r.by_day = days;
                }
            }
            EditorMsg::MonthMode(m) => {
                if let Some(r) = self.rule_mut() {
                    r.month_mode = m;
                }
            }
            EditorMsg::Ends(e) => {
                let start = self.start.date();
                let count = self.count_text.parse::<u32>().unwrap_or(10).clamp(1, 999);
                if let Some(r) = self.rule_mut() {
                    match e {
                        Ends::Never => {
                            r.count = None;
                            r.until = None;
                        }
                        Ends::Count => {
                            r.count = Some(count);
                            r.until = None;
                        }
                        Ends::Until => {
                            r.count = None;
                            r.until = Some(r.until.unwrap_or(add_days(start, 90)));
                        }
                    }
                }
                self.sync_texts();
            }
            EditorMsg::Count(t) => {
                self.count_text = t.chars().filter(char::is_ascii_digit).take(3).collect();
                if let (Ok(n), Some(r)) = (self.count_text.parse::<u32>(), self.rule_mut()) {
                    r.count = Some(n.clamp(1, 999));
                }
            }
            EditorMsg::AddReminder => {
                if self.reminders.len() < MAX_REMINDERS {
                    let value = self.next_reminder();
                    self.reminders.push(ReminderRow {
                        value,
                        original: None,
                        amount_text: String::new(),
                        time_text: String::new(),
                    });
                    self.sync_texts();
                }
            }
            EditorMsg::RemoveReminder(i) => {
                if i < self.reminders.len() {
                    self.reminders.remove(i);
                }
            }
            EditorMsg::ReminderAmount(i, t) => {
                if let Some(row) = self.reminders.get_mut(i) {
                    row.amount_text = t.chars().filter(char::is_ascii_digit).take(3).collect();
                    if let (Ok(n), Reminder::Before { amount, .. }) =
                        (row.amount_text.parse::<u32>(), &mut row.value)
                    {
                        *amount = n;
                    }
                }
            }
            EditorMsg::ReminderUnit(i, choice) => {
                if let Some(Reminder::Before { unit, .. }) =
                    self.reminders.get_mut(i).map(|r| &mut r.value)
                {
                    *unit = choice.unit;
                }
            }
            EditorMsg::ReminderDays(i, DayChoice(d)) => {
                if let Some(Reminder::DayAt { days, .. }) =
                    self.reminders.get_mut(i).map(|r| &mut r.value)
                {
                    *days = d;
                }
            }
            EditorMsg::ReminderTime(i, t) => {
                if let Some(row) = self.reminders.get_mut(i) {
                    if let (Some(m), Reminder::DayAt { minutes, .. }) =
                        (parse_time(&t), &mut row.value)
                    {
                        *minutes = m as u32;
                    }
                    row.time_text = t;
                }
            }
            EditorMsg::Dated(on) => {
                self.dated = on;
                if !on {
                    self.rule = RuleState::None;
                    self.custom = false;
                    self.open_date = None;
                    self.drop_typed_times();
                    self.sync_texts();
                    self.reminders
                        .retain(|r| matches!(r.value, Reminder::Kept(_)));
                }
            }
            EditorMsg::Priority(PriorityChoice(p)) => self.priority = p,
            EditorMsg::Save => {
                return if self.is_bad() || self.unread {
                    Outcome::None
                } else {
                    Outcome::Save
                };
            }
            EditorMsg::Cancel => return Outcome::Cancel,
            EditorMsg::Delete => return Outcome::Delete,
        }
        Outcome::None
    }

    // -- view -------------------------------------------------------------------------

    pub fn view<'a>(
        &'a self,
        p: &'static Palette,
        calendars: &'a [Calendar],
        today: NaiveDate,
    ) -> Element<'a, EditorMsg> {
        let label = |s: &'a str| styled(s, ts::LABEL).color(c(p.text_muted));
        let field = |name: &'a str, body: Element<'a, EditorMsg>| -> Element<'a, EditorMsg> {
            column![label(name), body].spacing(4).into()
        };
        // The date fields share what the time fields and the switch leave.
        let wide = |name: &'a str, body: Element<'a, EditorMsg>| -> Element<'a, EditorMsg> {
            column![label(name), body]
                .spacing(4)
                .width(Length::FillPortion(1))
                .into()
        };

        let head = row![
            styled(
                match (self.is_task(), self.is_new()) {
                    (false, true) => "New event",
                    (false, false) => "Edit event",
                    (true, true) => "New task",
                    (true, false) => "Edit task",
                },
                ts::HEADING
            ),
            space::horizontal(),
            widgets::icon_button(p, "x", "Close", Some(EditorMsg::Cancel), false),
        ]
        .align_y(Alignment::Center)
        .padding(Padding {
            top: 8.0,
            right: 8.0,
            bottom: 0.0,
            left: 16.0,
        })
        .height(48);

        let title = text_input("Add a title", &self.title)
            .id(Id::new(TITLE_ID))
            .on_input(EditorMsg::Title)
            .on_submit(EditorMsg::Save)
            .size(20)
            .line_height(iced::widget::text::LineHeight::Absolute(28.into()))
            .font(style::sans(700))
            .padding([7, 10])
            .style(style::text_input_style(p, false));

        let date_btn = |t: DateTarget, d: NaiveDate| -> Element<'a, EditorMsg> {
            button(
                row![
                    styled(fmt_date(d), ts::BODY)
                        .width(Length::Fill)
                        .wrapping(iced::widget::text::Wrapping::None),
                    icon("calendar", 16.0, c(p.text)),
                ]
                .align_y(Alignment::Center)
                .spacing(8),
            )
            .on_press(EditorMsg::ToggleDate(t))
            .padding([5, 10])
            .width(Length::Fill)
            .style(style::select_button(p))
            .into()
        };
        let time_field = |value: &'a str,
                          on: fn(String) -> EditorMsg,
                          invalid: bool|
         -> Element<'a, EditorMsg> {
            text_input("", value)
                .on_input(on)
                .on_submit(EditorMsg::CommitTimes)
                .font(style::mono(500))
                .size(14)
                .padding([5, 10])
                .align_x(Alignment::Center)
                .width(72)
                .style(style::text_input_style(p, invalid))
                .into()
        };
        let bad = self.shows_bad();
        let from_bad = parse_time(&self.from_text).is_none();
        let to_bad = parse_time(&self.to_text).is_none() || bad;
        let mut when = row![].spacing(8).align_y(Alignment::End);
        if self.is_task() {
            if self.dated {
                when = when.push(wide("Due", date_btn(DateTarget::Start, self.start.date())));
                if !self.all_day {
                    when = when.push(field(
                        "At",
                        time_field(&self.from_text, EditorMsg::FromText, from_bad),
                    ));
                }
                when = when
                    .push(widgets::switch(
                        p,
                        "All day",
                        self.all_day,
                        EditorMsg::AllDay,
                    ))
                    .push(widgets::icon_button(
                        p,
                        "x",
                        "No due date",
                        Some(EditorMsg::Dated(false)),
                        false,
                    ));
            } else {
                when = when.push(field(
                    "Due",
                    widgets::text_button(
                        p,
                        Btn::Ghost,
                        Some("calendar"),
                        "Add a due date",
                        None,
                        Some(EditorMsg::Dated(true)),
                    ),
                ));
            }
        } else {
            when = when.push(wide(
                "Starts",
                date_btn(DateTarget::Start, self.start.date()),
            ));
        }
        if !self.all_day && !self.is_task() {
            when = when
                .push(field(
                    "From",
                    time_field(&self.from_text, EditorMsg::FromText, from_bad),
                ))
                .push(field(
                    "To",
                    time_field(&self.to_text, EditorMsg::ToText, to_bad),
                ));
        }
        if !self.is_task() {
            when = when
                .push(wide("Ends", date_btn(DateTarget::End, self.last_day())))
                .push(widgets::switch(
                    p,
                    "All day",
                    self.all_day,
                    EditorMsg::AllDay,
                ));
        }

        let mut body = column![title, when].spacing(12);
        if matches!(self.open_date, Some(DateTarget::Start | DateTarget::End)) {
            body = body.push(self.picker(p, today));
        }
        let problem = if self.unread && (from_bad || parse_time(&self.to_text).is_none()) {
            Some(format!(
                "That is not a time. Type it like {}.",
                fmt_minutes(14 * 60 + 15, self.h24)
            ))
        } else {
            bad.then(|| "The event ends before it starts.".to_string())
        };
        if let Some(problem) = problem {
            body = body.push(
                row![
                    icon("info", 14.0, c(p.text)),
                    styled(problem, weighted(ts::CAPTION, 600))
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        }

        // Repeat and calendar.
        let start = self.start.date();
        let mut choices: Vec<RepeatChoice> = Preset::ALL
            .iter()
            .map(|p| RepeatChoice {
                preset: Some(*p),
                label: p.label(start),
            })
            .collect();
        if let RuleState::Kept(_) = &self.original_rule {
            choices.insert(
                0,
                RepeatChoice {
                    preset: None,
                    label: "Keep the current rule".into(),
                },
            );
        }
        let current = if self.custom {
            Some(Preset::Custom)
        } else {
            match &self.rule {
                RuleState::None => Some(Preset::None),
                RuleState::Rule(r) => Some(Preset::of(Some(r), start)),
                RuleState::Kept(_) => None,
            }
        };
        let selected = choices.iter().find(|c| c.preset == current).cloned();
        let repeat = pick_list(choices, selected, EditorMsg::Repeat)
            .font(style::sans(400))
            .text_size(14)
            .padding([6, 10])
            .width(Length::Fill)
            .style(style::pick_list_style(p, false))
            .menu_style(style::menu_style(p));
        // Read-only calendars take no new events; the event's own stays listed. Nor do
        // calendars for the other kind.
        let cals: Vec<CalChoice> = calendars
            .iter()
            .filter(|c| (!c.read_only && c.takes(self.kind)) || c.id == self.calendar)
            .map(|c| CalChoice {
                id: c.id.clone(),
                name: c.name.clone(),
            })
            .collect();
        let cal_sel = cals.iter().find(|c| c.id == self.calendar).cloned();
        let cal_color = calendars
            .iter()
            .find(|c| c.id == self.calendar)
            .map(|c| c.color)
            .unwrap_or(crate::colors::Tint::Named(crate::theme::CalColor::Grey));
        let calendar = container(
            row![
                style::swatch(p, cal_color, 10.0),
                pick_list(cals, cal_sel, EditorMsg::Calendar)
                    .font(style::sans(400))
                    .text_size(14)
                    .padding([6, 4])
                    .width(Length::Fill)
                    .style(style::pick_list_style(p, true))
                    .menu_style(style::menu_style(p)),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        .padding(Padding {
            left: 10.0,
            right: 6.0,
            ..Padding::ZERO
        })
        .height(32)
        .style(style::field_box(p, false));
        if self.is_task() {
            let mut levels: Vec<PriorityChoice> = [None, Some(1), Some(5), Some(9)]
                .into_iter()
                .map(PriorityChoice)
                .collect();
            // A priority from another app stays as it is unless changed.
            if let Some(i) = levels
                .iter()
                .position(|l| priority_word(l.0) == priority_word(self.priority))
            {
                levels[i] = PriorityChoice(self.priority);
            }
            let priority = pick_list(
                levels,
                Some(PriorityChoice(self.priority)),
                EditorMsg::Priority,
            )
            .font(style::sans(400))
            .text_size(14)
            .padding([6, 10])
            .width(Length::Fill)
            .style(style::pick_list_style(p, false))
            .menu_style(style::menu_style(p));
            let mut line = row![].spacing(12);
            if self.dated {
                line = line.push(field("Repeat", repeat.into()));
            }
            body = body.push(
                line.push(field("List", calendar.into()))
                    .push(field("Priority", priority.into())),
            );
        } else {
            body = body.push(
                row![
                    field("Repeat", repeat.into()),
                    field("Calendar", calendar.into())
                ]
                .spacing(12),
            );
        }

        if self.custom
            && let RuleState::Rule(r) = &self.rule
        {
            body = body.push(self.recurrence(p, r, today));
        }

        if !self.is_task() || self.dated || !self.reminders.is_empty() {
            body = body.push(field("Reminders", self.reminder_rows(p)));
        }

        let location = container(
            row![
                icon("map-pin", 16.0, c(p.text)),
                text_input("Add a place or a link", &self.location)
                    .on_input(EditorMsg::Location)
                    .size(14)
                    .padding([6, 0])
                    .style(style::bare_input(p)),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([0, 10])
        .height(32)
        .style(style::field_box(p, false));
        if !self.is_task() {
            body = body.push(field("Location", location.into()));
        }
        body = body.push(field(
            if self.is_task() {
                "Notes"
            } else {
                "Description"
            },
            text_editor(&self.description)
                .placeholder(if self.is_task() {
                    "Notes, links"
                } else {
                    "Notes, agenda, links"
                })
                .on_action(EditorMsg::Description)
                .size(14)
                .line_height(iced::widget::text::LineHeight::Absolute(20.into()))
                .padding([8, 10])
                .height(Length::Fixed(100.0))
                .style(style::text_editor_style(p))
                .into(),
        ));

        let mut foot = row![].spacing(8).align_y(Alignment::Center);
        if !self.is_new() {
            foot = foot.push(widgets::text_button(
                p,
                Btn::Ghost,
                Some("trash"),
                "Delete",
                None,
                Some(EditorMsg::Delete),
            ));
        }
        foot = foot
            .push(space::horizontal())
            .push(widgets::text_button(
                p,
                Btn::Quiet,
                None,
                "Cancel",
                None,
                Some(EditorMsg::Cancel),
            ))
            .push(widgets::text_button(
                p,
                Btn::Primary,
                None,
                "Save",
                Some("Ctrl ↵"),
                (!bad).then_some(EditorMsg::Save),
            ));

        let dialog = column![
            head,
            scrollable(container(body).padding(Padding {
                top: 8.0,
                right: 16.0,
                bottom: 16.0,
                left: 16.0
            }))
            .style(style::scrollable_style(p))
            .height(Length::Shrink),
            style::hairline(c(p.line), true),
            container(foot).padding([12, 16]),
        ];
        container(dialog)
            .width(600)
            .max_height(760)
            .style(style::panel(p, true))
            .into()
    }

    fn reminder_rows<'a>(&'a self, p: &'static Palette) -> Element<'a, EditorMsg> {
        let mut col = column![].spacing(6);
        for (i, row_state) in self.reminders.iter().enumerate() {
            let controls: Element<'a, EditorMsg> = match &row_state.value {
                Reminder::Before { amount, unit } => {
                    let choices: Vec<UnitChoice> = Unit::ALL
                        .iter()
                        .map(|u| UnitChoice {
                            unit: *u,
                            amount: *amount,
                        })
                        .collect();
                    let current = UnitChoice {
                        unit: *unit,
                        amount: *amount,
                    };
                    row![
                        text_input("", &row_state.amount_text)
                            .on_input(move |t| EditorMsg::ReminderAmount(i, t))
                            .on_submit(EditorMsg::CommitTimes)
                            .font(style::mono(500))
                            .size(14)
                            .padding([5, 10])
                            .align_x(Alignment::Center)
                            .width(64)
                            .style(style::text_input_style(p, row_state.amount_text.is_empty())),
                        pick_list(choices, Some(current), move |u| EditorMsg::ReminderUnit(
                            i, u
                        ))
                        .font(style::sans(400))
                        .text_size(14)
                        .padding([6, 10])
                        .width(168)
                        .style(style::pick_list_style(p, false))
                        .menu_style(style::menu_style(p)),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .into()
                }
                Reminder::DayAt { days, .. } => {
                    let mut choices: Vec<DayChoice> =
                        [0, 1, 2, 3, 7, 14].into_iter().map(DayChoice).collect();
                    if !choices.contains(&DayChoice(*days)) {
                        choices.push(DayChoice(*days));
                        choices.sort_by_key(|d| d.0);
                    }
                    row![
                        pick_list(choices, Some(DayChoice(*days)), move |d| {
                            EditorMsg::ReminderDays(i, d)
                        })
                        .font(style::sans(400))
                        .text_size(14)
                        .padding([6, 10])
                        .width(168)
                        .style(style::pick_list_style(p, false))
                        .menu_style(style::menu_style(p)),
                        styled("at", ts::BODY),
                        text_input("", &row_state.time_text)
                            .on_input(move |t| EditorMsg::ReminderTime(i, t))
                            .on_submit(EditorMsg::CommitTimes)
                            .font(style::mono(500))
                            .size(14)
                            .padding([5, 10])
                            .align_x(Alignment::Center)
                            .width(96)
                            .style(style::text_input_style(
                                p,
                                parse_time(&row_state.time_text).is_none()
                            )),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .into()
                }
                Reminder::Kept(_) => container(styled(
                    row_state.value.describe(self.h24, self.tz, self.edge()),
                    ts::BODY,
                ))
                .center_y(32)
                .into(),
            };
            col = col.push(
                row![
                    icon("bell", 16.0, c(p.text)),
                    controls,
                    space::horizontal(),
                    widgets::icon_button_sm(
                        p,
                        "x",
                        "Remove reminder",
                        Some(EditorMsg::RemoveReminder(i)),
                        false
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        let can_add = self.reminders.len() < MAX_REMINDERS && (!self.is_task() || self.dated);
        col = col.push(row![widgets::text_button(
            p,
            Btn::Ghost,
            Some("plus"),
            if self.reminders.is_empty() {
                "Add a reminder"
            } else {
                "Add another"
            },
            None,
            can_add.then_some(EditorMsg::AddReminder),
        )]);
        col.into()
    }

    fn picker<'a>(&'a self, p: &'static Palette, today: NaiveDate) -> Element<'a, EditorMsg> {
        let sel = match self.open_date {
            Some(DateTarget::Start) => self.start.date(),
            Some(DateTarget::End) => self.last_day(),
            _ => self
                .rule
                .rule()
                .and_then(|r| r.until)
                .unwrap_or(self.start.date()),
        };
        container(widgets::mini_month(
            p,
            self.picker_month,
            today,
            None,
            Some(sel),
            false,
            0,
            EditorMsg::PickDate,
            EditorMsg::PickerMonth,
        ))
        .padding(8)
        .style(style::panel(p, false))
        .into()
    }

    fn recurrence<'a>(
        &'a self,
        p: &'static Palette,
        r: &'a Rule,
        today: NaiveDate,
    ) -> Element<'a, EditorMsg> {
        let start = self.start.date();
        let word = |s: &'a str| {
            container(styled(s, ts::LABEL).color(c(p.text_muted)))
                .width(44)
                .center_y(32)
        };
        let iv = r.interval.max(1);
        let freqs: Vec<FreqChoice> = Freq::ALL
            .iter()
            .map(|f| FreqChoice {
                freq: *f,
                plural: iv > 1,
            })
            .collect();
        let cur = FreqChoice {
            freq: r.freq,
            plural: iv > 1,
        };
        let every = row![
            word("Every"),
            text_input("", &self.interval_text)
                .on_input(EditorMsg::Interval)
                .font(style::mono(500))
                .size(14)
                .padding([6, 10])
                .width(56)
                .style(style::text_input_style(p, false)),
            pick_list(freqs, Some(cur), EditorMsg::Freq)
                .font(style::sans(400))
                .text_size(14)
                .padding([6, 10])
                .width(112)
                .style(style::pick_list_style(p, false))
                .menu_style(style::menu_style(p)),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let mut col = column![every].spacing(8);

        match r.freq {
            Freq::Weekly => {
                let days = r.days(start);
                let mut wds = row![].spacing(4);
                for (i, l) in WD_LETTER.iter().enumerate() {
                    let on = days.contains(&i);
                    wds = wds.push(widgets::weekday_toggle(
                        p,
                        l,
                        WD_LONG[i],
                        on,
                        EditorMsg::Weekday(i),
                    ));
                }
                col = col.push(row![word("On"), wds].spacing(8).align_y(Alignment::Center));
            }
            Freq::Monthly => {
                let nth =
                    ["first", "second", "third", "fourth", "last"][position_in_month(start) - 1];
                let opts = column![
                    widgets::radio(
                        p,
                        format!("day {}", start.day()),
                        r.month_mode == MonthMode::Date,
                        EditorMsg::MonthMode(MonthMode::Date)
                    ),
                    widgets::radio(
                        p,
                        format!("the {nth} {}", WD_LONG[wd(start)]),
                        r.month_mode == MonthMode::Weekday,
                        EditorMsg::MonthMode(MonthMode::Weekday)
                    ),
                ]
                .spacing(2);
                col = col.push(row![word("On"), opts].spacing(8));
            }
            _ => {}
        }

        let ends = if r.count.is_some() {
            Ends::Count
        } else if r.until.is_some() {
            Ends::Until
        } else {
            Ends::Never
        };
        let until_field: Element<'a, EditorMsg> = match r.until {
            Some(u) if ends == Ends::Until => button(
                row![
                    styled(fmt_date(u), ts::BODY)
                        .width(Length::Fill)
                        .wrapping(iced::widget::text::Wrapping::None),
                    icon("calendar", 16.0, c(p.text)),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .on_press(EditorMsg::ToggleDate(DateTarget::Until))
            .padding([5, 10])
            .width(168)
            .style(style::select_button(p))
            .into(),
            _ => styled("a date", ts::BODY).into(),
        };
        let count_field: Element<'a, EditorMsg> = if ends == Ends::Count {
            row![
                text_input("", &self.count_text)
                    .on_input(EditorMsg::Count)
                    .font(style::mono(500))
                    .size(14)
                    .padding([6, 10])
                    .width(64)
                    .style(style::text_input_style(p, false)),
                styled(if r.count == Some(1) { "time" } else { "times" }, ts::BODY),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into()
        } else {
            styled("a number of times", ts::BODY).into()
        };
        let mut end_opts = column![
            widgets::radio(
                p,
                "never".to_string(),
                ends == Ends::Never,
                EditorMsg::Ends(Ends::Never)
            ),
            row![
                widgets::radio(
                    p,
                    "on".to_string(),
                    ends == Ends::Until,
                    EditorMsg::Ends(Ends::Until)
                ),
                until_field
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            row![
                widgets::radio(
                    p,
                    "after".to_string(),
                    ends == Ends::Count,
                    EditorMsg::Ends(Ends::Count)
                ),
                count_field
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(2);
        if self.open_date == Some(DateTarget::Until) {
            end_opts = end_opts.push(self.picker(p, today));
        }
        col = col.push(row![word("Ends"), end_opts].spacing(8));
        col = col.push(style::hairline(c(p.line), true));
        col = col.push(
            row![
                icon("repeat", 14.0, c(p.text)),
                styled(r.describe(start), weighted(ts::CAPTION, 600))
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
        container(col)
            .padding(12)
            .style(move |_| container::Style {
                border: iced::Border {
                    color: c(p.line_strong),
                    width: 1.0,
                    radius: radius::MD.into(),
                },
                ..container::Style::default()
            })
            .into()
    }
}

/// What an item's reminders count from: an event's start, a task's due time.
pub fn edge_of(kind: ItemKind) -> Related {
    match kind {
        ItemKind::Event => Related::Start,
        ItemKind::Todo => Related::End,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    fn event(start: &str, end: &str) -> Editor {
        Editor::new(
            None,
            "123".into(),
            at(start),
            at(end),
            false,
            RuleState::None,
            "personal".into(),
            String::new(),
            "",
            true,
            ReminderSetup {
                alarms: Vec::new(),
                defaults: Defaults::default(),
                tz: chrono_tz::UTC,
            },
            None,
        )
    }

    fn from(e: &mut Editor, t: &str) {
        e.update(EditorMsg::FromText(t.into()));
    }

    fn to(e: &mut Editor, t: &str) {
        e.update(EditorMsg::ToText(t.into()));
    }

    fn saves(e: &mut Editor) -> bool {
        matches!(e.update(EditorMsg::Save), Outcome::Save)
    }

    #[test]
    fn a_new_start_keeps_the_length() {
        let mut e = event("2026-12-26 18:00", "2026-12-26 19:00");
        from(&mut e, "2000");
        assert_eq!(e.to_text, "21:00");
        assert!(saves(&mut e));
        assert_eq!(e.start, at("2026-12-26 20:00"));
        assert_eq!(e.end, at("2026-12-26 21:00"));
    }

    #[test]
    fn a_typed_end_wins_over_the_length() {
        let mut e = event("2026-12-27 06:00", "2026-12-27 12:15");
        to(&mut e, "14:15");
        from(&mut e, "1233");
        assert_eq!(e.to_text, "14:15");
        assert!(saves(&mut e));
        assert_eq!(e.start, at("2026-12-27 12:33"));
        assert_eq!(e.end, at("2026-12-27 14:15"));
    }

    #[test]
    fn an_end_before_the_start_is_not_saved() {
        let mut e = event("2026-12-26 18:00", "2026-12-26 19:00");
        from(&mut e, "20:00");
        to(&mut e, "19:00");
        assert!(!saves(&mut e));
        assert!(e.shows_bad());
        // Mending the start keeps the end that was typed.
        from(&mut e, "18:30");
        assert!(!e.shows_bad());
        assert_eq!(e.to_text, "19:00");
        assert!(saves(&mut e));
        assert_eq!(e.start, at("2026-12-26 18:30"));
        assert_eq!(e.end, at("2026-12-26 19:00"));
    }

    #[test]
    fn a_short_event_may_run_overnight() {
        let mut e = event("2026-12-26 22:00", "2026-12-26 23:00");
        to(&mut e, "1:00");
        assert!(saves(&mut e));
        assert_eq!(e.end, at("2026-12-27 01:00"));
        // And comes back to its day.
        to(&mut e, "23:30");
        assert!(saves(&mut e));
        assert_eq!(e.end, at("2026-12-26 23:30"));
    }

    #[test]
    fn an_unreadable_time_is_not_saved() {
        for text in ["14:1", "14;15", ""] {
            let mut e = event("2026-12-27 06:00", "2026-12-27 12:15");
            from(&mut e, "1233");
            to(&mut e, text);
            // Ctrl Enter in the field commits before it saves.
            e.update(EditorMsg::CommitTimes);
            assert!(!saves(&mut e), "{text:?}");
            assert_eq!(e.to_text, text);
            to(&mut e, "14:15");
            assert!(saves(&mut e));
            assert_eq!(e.start, at("2026-12-27 12:33"));
            assert_eq!(e.end, at("2026-12-27 14:15"));
        }
    }

    #[test]
    fn all_day_forgets_an_unreadable_time() {
        let mut e = event("2026-12-27 06:00", "2026-12-27 12:15");
        to(&mut e, "nonsense");
        e.update(EditorMsg::AllDay(true));
        assert!(saves(&mut e));
    }

    #[test]
    fn a_picked_end_day_stays() {
        let mut e = event("2026-12-26 20:00", "2026-12-26 21:00");
        e.update(EditorMsg::ToggleDate(DateTarget::End));
        e.update(EditorMsg::PickDate(at("2026-12-27 00:00").date()));
        to(&mut e, "19:00");
        assert!(saves(&mut e));
        assert_eq!(e.end, at("2026-12-27 19:00"));
    }
}
