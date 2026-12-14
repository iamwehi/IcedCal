//! Sample calendars, events laid out around the current week, and tasks, for `--demo`.
//! A port of the design's `seed.js`.

use chrono::{Datelike, NaiveDate, NaiveDateTime};
use chrono_tz::Tz;
use icedcal_core::{Alarm, IcalDuration, Related, Trigger};

use crate::dates::{add_days, add_months, at_minutes, start_of_day, start_of_week};
use crate::rules::{Freq, MonthMode, Rule};
use crate::store::{Calendar, Entry, new_object, new_task};
use crate::theme::CalColor;

pub fn calendars() -> Vec<Calendar> {
    let cal = |id: &str, name: &str, color: CalColor| {
        Calendar::local(id, name, crate::colors::Tint::Named(color))
    };
    vec![
        cal("work", "Work", CalColor::Blue),
        cal("personal", "Personal", CalColor::Green),
        cal("training", "Training", CalColor::Purple),
        cal("deadlines", "Deadlines", CalColor::Red),
        cal("social", "Social", CalColor::Yellow),
        cal("holidays", "Holidays", CalColor::Grey),
    ]
}

pub fn entries(today: NaiveDate, tz: Tz) -> Vec<Entry> {
    let w = start_of_week(today, 0);
    let t = |day: i64, h: i64, m: i64| at_minutes(add_days(w, day), h * 60 + m);
    let day = |d: i64| start_of_day(add_days(w, d));
    let sat = add_days(w, 5);
    let ymd = |y: i32, m: u32, d: u32| start_of_day(NaiveDate::from_ymd_opt(y, m, d).unwrap());

    struct Ev {
        cal: &'static str,
        title: &'static str,
        start: NaiveDateTime,
        end: NaiveDateTime,
        all_day: bool,
        location: &'static str,
        description: &'static str,
        rule: Option<Rule>,
    }
    let ev = |cal, title, start, end| Ev {
        cal,
        title,
        start,
        end,
        all_day: false,
        location: "",
        description: "",
        rule: None,
    };
    let weekly = |days: &[usize]| Some(Rule::weekly(days.to_vec()));
    let mut biweekly = Rule::weekly(vec![3]);
    biweekly.interval = 2;
    let rent_month = add_months(w, -2);

    let list = vec![
        Ev {
            rule: weekly(&[0, 1, 2, 3, 4]),
            location: "Call",
            ..ev("work", "Standup", t(-56, 9, 30), t(-56, 9, 45))
        },
        Ev {
            rule: weekly(&[0, 2, 4]),
            description: "Notifications off. One problem, start to finish.",
            ..ev("work", "Deep work", t(-28, 10, 0), t(-28, 12, 0))
        },
        Ev {
            rule: weekly(&[1]),
            location: "Room 4, second floor",
            description: "Agenda\n1. Open questions from last week\n2. Walk through the new flows\n3. Decide what ships",
            ..ev("work", "Design review", t(-27, 14, 0), t(-27, 15, 0))
        },
        Ev {
            description: "Two pull requests waiting since Friday.",
            ..ev("work", "Code review", t(1, 14, 30), t(1, 15, 15))
        },
        Ev {
            rule: Some(biweekly),
            ..ev("work", "1:1 with Mira", t(-11, 11, 0), t(-11, 11, 30))
        },
        Ev {
            location: "Canteen",
            ..ev("work", "Team lunch", t(2, 12, 30), t(2, 13, 30))
        },
        Ev {
            location: "Main hall",
            description: "Bring the numbers for the last quarter and three proposals for the next one.\n\nFirst half: review. Second half: priorities and owners.",
            ..ev("work", "Quarterly planning", t(3, 13, 0), t(3, 16, 30))
        },
        Ev {
            all_day: true,
            location: "Lakeside house",
            ..ev("work", "Offsite", day(3), day(5))
        },
        ev("personal", "Writing", t(0, 7, 0), t(0, 8, 30)),
        Ev {
            description: "Ask about the filing deadline and which receipts to keep.",
            ..ev(
                "personal",
                "Call with the accountant",
                t(0, 15, 30),
                t(0, 16, 0),
            )
        },
        Ev {
            location: "12 Harbour Street",
            description: "Bring the insurance card.",
            ..ev("personal", "Dentist", t(2, 16, 0), t(2, 16, 45))
        },
        Ev {
            rule: weekly(&[5]),
            ..ev("personal", "Water the plants", t(5, 9, 45), t(5, 10, 0))
        },
        Ev {
            rule: weekly(&[6]),
            description: "Clear the inbox, check next week, pick three things that matter.",
            ..ev("personal", "Weekly review", t(-22, 17, 0), t(-22, 17, 45))
        },
        Ev {
            rule: weekly(&[1, 3]),
            ..ev("training", "Gym", t(-55, 18, 30), t(-55, 19, 45))
        },
        Ev {
            rule: weekly(&[5]),
            location: "River path",
            ..ev("training", "Long run", t(-51, 8, 0), t(-51, 9, 30))
        },
        Ev {
            description: "Freeze at 21:00. Rollback plan is in the runbook.",
            ..ev("deadlines", "Release window", t(4, 22, 0), t(5, 1, 0))
        },
        Ev {
            all_day: true,
            rule: Some(Rule::monthly(MonthMode::Date)),
            ..ev(
                "deadlines",
                "Rent due",
                start_of_day(rent_month),
                start_of_day(add_days(rent_month, 1)),
            )
        },
        ev("deadlines", "Report due", t(4, 17, 0), t(4, 17, 30)),
        Ev {
            all_day: true,
            rule: Some(Rule::new(Freq::Yearly)),
            ..ev(
                "social",
                "Anna’s birthday",
                ymd(sat.year() - 3, sat.month(), sat.day().min(28)),
                ymd(sat.year() - 3, sat.month(), sat.day().min(28)) + chrono::Duration::days(1),
            )
        },
        Ev {
            location: "Their place",
            description: "Bring dessert.",
            ..ev(
                "social",
                "Dinner with Lena and Tom",
                t(5, 19, 30),
                t(5, 22, 0),
            )
        },
        Ev {
            rule: Some(Rule::monthly(MonthMode::Weekday)),
            location: "Library, room B",
            ..ev("social", "Reading group", t(2, 19, 0), t(2, 20, 30))
        },
        Ev {
            all_day: true,
            rule: Some(Rule::new(Freq::Yearly)),
            ..ev(
                "holidays",
                "New Year’s Day",
                ymd(w.year() - 1, 1, 1),
                ymd(w.year() - 1, 1, 2),
            )
        },
    ];

    // Some events remind, as they would in a real calendar.
    let reminders = |title: &str| -> &'static [&'static str] {
        match title {
            "Standup" => &["-PT5M"],
            "Design review" => &["-PT10M", "-P1D"],
            "Code review" => &["-PT15M"],
            "1:1 with Mira" => &["PT0S"],
            "New Year’s Day" => &["-PT15H"],
            _ => &[],
        }
    };

    let mut out: Vec<Entry> = list
        .into_iter()
        .map(|e| {
            let mut obj = new_object(
                e.title,
                e.start,
                e.end,
                e.all_day,
                e.location,
                e.description,
                e.rule.as_ref(),
                tz,
            );
            let alarms = reminders(e.title)
                .iter()
                .filter_map(|t| IcalDuration::parse(t))
                .map(|d| Alarm::display(Trigger::from_start(d), "Reminder"))
                .collect();
            obj.items[0].set_alarms(alarms);
            Entry {
                id: uuid::Uuid::new_v4().to_string(),
                calendar: e.cal.to_string(),
                obj,
            }
        })
        .collect();
    out.extend(tasks(today, tz));
    out
}

/// Tasks around today: one overdue, some due soon, one repeating, one undated, one done.
fn tasks(today: NaiveDate, tz: Tz) -> Vec<Entry> {
    let on = |d: i64| start_of_day(add_days(today, d));
    let at = |d: i64, h: i64| at_minutes(add_days(today, d), h * 60);
    // (calendar, title, due, all day, priority, repeats, reminder before due, done)
    type T = (
        &'static str,
        &'static str,
        Option<NaiveDateTime>,
        bool,
        Option<u8>,
        bool,
        Option<&'static str>,
        bool,
    );
    let list: [T; 7] = [
        (
            "work",
            "Send the November invoice",
            Some(on(-1)),
            true,
            Some(1),
            false,
            None,
            false,
        ),
        (
            "personal",
            "Book train tickets",
            Some(at(0, 17)),
            false,
            None,
            false,
            Some("-PT30M"),
            false,
        ),
        (
            "personal",
            "Clean the fridge",
            Some(on(0)),
            true,
            None,
            true,
            Some("PT9H"),
            false,
        ),
        (
            "work",
            "Review the onboarding flow",
            Some(on(1)),
            true,
            Some(5),
            false,
            None,
            false,
        ),
        (
            "personal",
            "Renew passport",
            Some(on(10)),
            true,
            Some(9),
            false,
            None,
            false,
        ),
        (
            "social",
            "Find a birthday present for Anna",
            None,
            true,
            None,
            false,
            None,
            false,
        ),
        (
            "work",
            "Read the security handbook",
            Some(on(-3)),
            true,
            None,
            false,
            None,
            true,
        ),
    ];
    list.into_iter()
        .map(
            |(cal, title, due, all_day, priority, repeats, before, done)| {
                let rule = repeats.then(|| Rule::weekly(vec![crate::dates::wd(today)]));
                let mut obj = new_task(title, due, all_day, "", rule.as_ref(), priority, tz);
                if let Some(offset) = before.and_then(IcalDuration::parse) {
                    let trigger = Trigger::Relative {
                        offset,
                        related: Related::End,
                    };
                    obj.items[0].set_alarms(vec![Alarm::display(trigger, "Reminder")]);
                }
                if done {
                    obj.items[0].set_completed(true);
                }
                Entry {
                    id: uuid::Uuid::new_v4().to_string(),
                    calendar: cal.to_string(),
                    obj,
                }
            },
        )
        .collect()
}
