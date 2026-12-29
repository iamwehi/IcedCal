//! The task list beside the grid: tasks of the visible calendars, grouped by when they
//! are due, with a box to tick each off and a field to add one.

use chrono::{Datelike, NaiveDate, NaiveDateTime};
use iced::widget::text::LineHeight;
use iced::widget::{
    Column, button, column, container, rich_text, row, scrollable, space, span, text_input,
};
use iced::{Alignment, Background, Border, Element, Length, Padding};

use crate::app::{App, Message};
use crate::dates::{add_days, fmt_date, fmt_day, fmt_time};
use crate::store::Instance;
use crate::style::{self, Btn, button_style, c, cal_mark, icon, styled, weighted};
use crate::theme::{Palette, radius, size, text as ts};
use crate::widgets;

pub const DRAFT_ID: &str = "task-draft";
/// How many ticked-off tasks the list shows, newest first.
const DONE_SHOWN: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Overdue,
    Today,
    Tomorrow,
    Upcoming,
    NoDate,
    Done,
}

impl Group {
    fn title(self) -> &'static str {
        match self {
            Group::Overdue => "Overdue",
            Group::Today => "Today",
            Group::Tomorrow => "Tomorrow",
            Group::Upcoming => "Upcoming",
            Group::NoDate => "No due date",
            Group::Done => "Completed",
        }
    }
}

pub fn group_of(t: &Instance, now: NaiveDateTime) -> Group {
    let Some(task) = &t.task else {
        return Group::NoDate;
    };
    if task.is_done() {
        return Group::Done;
    }
    let Some(due) = task.due else {
        return Group::NoDate;
    };
    let today = now.date();
    if task.is_overdue(t.all_day, now) {
        Group::Overdue
    } else if due.date() == today {
        Group::Today
    } else if due.date() == add_days(today, 1) {
        Group::Tomorrow
    } else {
        Group::Upcoming
    }
}

/// What tasks sort by: due time (a due date before the times on that day), then
/// priority, then title.
fn rank(t: &Instance) -> impl Ord + use<> {
    let task = t.task.as_ref();
    (
        task.and_then(|k| k.due)
            .map(|d| (d.date(), !t.all_day, d.time())),
        task.and_then(|k| k.priority)
            .filter(|p| *p > 0)
            .unwrap_or(10),
        t.title.to_lowercase(),
    )
}

/// Indices of the tasks the grids show on `day`: those due then, or starting then if
/// they have no due date. Ticked-off ones keep their place, so that ticking a task
/// does not move the others under the pointer.
pub fn on_day(tasks: &[Instance], day: NaiveDate) -> Vec<usize> {
    let mut out: Vec<usize> = (0..tasks.len())
        .filter(|&i| tasks[i].start.date() == day)
        .collect();
    out.sort_by_cached_key(|&i| rank(&tasks[i]));
    out
}

/// The tasks in their groups, in the order the list shows them: by due time (a due
/// date before the times on that day), then priority, then title. Ticked-off ones
/// come last, latest first.
pub fn grouped(tasks: &[Instance], now: NaiveDateTime) -> Vec<(Group, Vec<&Instance>)> {
    let mut all: Vec<(Group, &Instance)> = tasks.iter().map(|t| (group_of(t, now), t)).collect();
    all.sort_by(|(ga, a), (gb, b)| {
        ga.cmp(gb).then_with(|| {
            if *ga == Group::Done {
                let done = |t: &Instance| t.task.as_ref().and_then(|k| k.completed);
                done(b).cmp(&done(a)).then_with(|| rank(a).cmp(&rank(b)))
            } else {
                rank(a).cmp(&rank(b))
            }
        })
    });
    let mut out: Vec<(Group, Vec<&Instance>)> = Vec::new();
    for (g, t) in all {
        match out.last_mut() {
            Some((last, list)) if *last == g => list.push(t),
            _ => out.push((g, vec![t])),
        }
    }
    out
}

/// "Today", "Tomorrow", "Yesterday" or the date, with the time if there is one.
fn due_words(due: NaiveDateTime, all_day: bool, now: NaiveDateTime, h24: bool) -> String {
    let today = now.date();
    let day = match due.date() {
        d if d == today => "Today".to_string(),
        d if d == add_days(today, 1) => "Tomorrow".to_string(),
        d if d == add_days(today, -1) => "Yesterday".to_string(),
        d if d.year() == today.year() => fmt_day(d),
        d => fmt_date(d),
    };
    if all_day {
        day
    } else {
        format!("{day}, {}", fmt_time(due, h24))
    }
}

/// "!!!" for high, "!!" for medium, "!" for low.
fn priority_marks(p: Option<u8>) -> Option<&'static str> {
    match p? {
        1..=4 => Some("!!!"),
        5 => Some("!!"),
        6..=9 => Some("!"),
        _ => None,
    }
}

impl App {
    pub fn tasks_panel(&self, p: &'static Palette) -> Element<'_, Message> {
        let head = row![
            styled("Tasks", ts::HEADING),
            space::horizontal(),
            widgets::icon_button(p, "plus", "New task", Some(Message::NewTask), false),
            widgets::icon_button(p, "x", "Hide tasks", Some(Message::ToggleTasks), false),
        ]
        .spacing(2)
        .align_y(Alignment::Center);

        let can_add = self.task_list().is_some();
        let mut draft = text_input(
            if can_add {
                "Add a task"
            } else {
                "No calendar takes tasks"
            },
            &self.task_draft,
        )
        .id(DRAFT_ID)
        .size(14)
        .padding(Padding {
            top: 6.0,
            right: 10.0,
            bottom: 6.0,
            left: 32.0,
        })
        .style(style::text_input_style(p, false));
        if can_add {
            draft = draft
                .on_input(Message::TaskDraft)
                .on_submit(Message::AddTask);
        }
        let draft = iced::widget::stack![
            draft,
            container(icon("plus", 16.0, c(p.text_muted)))
                .padding(Padding {
                    left: 10.0,
                    ..Padding::ZERO
                })
                .center_y(32),
        ];

        let mut list = Column::new().spacing(2);
        let groups = grouped(&self.tasks, self.now);
        let open = groups.iter().filter(|(g, _)| *g != Group::Done).count();
        if open == 0 {
            list = list.push(
                container(styled("Nothing to do.", ts::BODY).color(c(p.text_muted)))
                    .padding([8, 4]),
            );
        }
        let mut done_count = 0;
        for (g, items) in &groups {
            if *g == Group::Done {
                done_count = items.len();
                if !self.show_done {
                    continue;
                }
            }
            let mut title = row![
                styled(g.title(), ts::LABEL).color(c(if *g == Group::Overdue {
                    p.cal_red_mark
                } else {
                    p.text_muted
                }))
            ]
            .spacing(6);
            if *g != Group::Done {
                title =
                    title.push(styled(items.len().to_string(), ts::CAPTION).color(c(p.text_faint)));
            }
            list = list.push(container(title).padding(Padding {
                top: 12.0,
                bottom: 2.0,
                left: 4.0,
                ..Padding::ZERO
            }));
            for t in items.iter().take(if *g == Group::Done {
                DONE_SHOWN
            } else {
                usize::MAX
            }) {
                list = list.push(self.task_row(p, t));
            }
        }
        if done_count > 0 {
            let label = if self.show_done {
                "Hide completed".to_string()
            } else {
                format!("Show completed ({done_count})")
            };
            list = list.push(
                container(
                    button(styled(label, weighted(ts::CAPTION, 600)).color(c(p.text_muted)))
                        .on_press(Message::ShowDone(!self.show_done))
                        .padding([4, 4])
                        .style(button_style(p, Btn::Ghost)),
                )
                .padding(Padding {
                    top: 12.0,
                    ..Padding::ZERO
                }),
            );
        }

        let content = column![
            head,
            draft,
            scrollable(container(list).padding(Padding {
                right: 8.0,
                ..Padding::ZERO
            }))
            .height(Length::Fill)
            .style(style::scrollable_style(p)),
        ]
        .spacing(12)
        .height(Length::Fill);
        row![
            style::hairline(c(p.line_strong), false),
            container(content)
                .padding(Padding {
                    top: 12.0,
                    right: 8.0,
                    bottom: 12.0,
                    left: 16.0
                })
                .width(size::TASKS_W - 1.0)
                .height(Length::Fill)
                .style(style::ground(c(p.surface_sunken))),
        ]
        .into()
    }

    fn task_row<'a>(&'a self, p: &'static Palette, t: &'a Instance) -> Element<'a, Message> {
        let task = t.task.as_ref().expect("a task");
        let done = task.is_done();
        let mark = cal_mark(p, t.color);
        let tick = button(
            container(if done {
                icon("check", 12.0, c(p.surface))
            } else {
                space::horizontal().width(0).into()
            })
            .center(18)
            .style(move |_| container::Style {
                background: done.then_some(Background::Color(mark)),
                border: Border {
                    color: mark,
                    width: 1.5,
                    radius: radius::FULL.into(),
                },
                ..container::Style::default()
            }),
        )
        .padding(3)
        .on_press(Message::TaskDone(t.id.clone(), !done))
        .style(button_style(p, Btn::Icon { active: false }));
        let tick = widgets::tip(
            p,
            tick,
            if done {
                "Mark as not done"
            } else {
                "Mark as done"
            },
        );

        let title = if t.title.trim().is_empty() {
            "No title".to_string()
        } else {
            t.title.clone()
        };
        let mut name = row![
            rich_text![span::<(), _>(title).strikethrough(done)]
                .size(ts::BODY.size)
                .line_height(LineHeight::Absolute(ts::BODY.line_height.into()))
                .font(style::font_of(ts::BODY))
                .color(c(if done { p.text_muted } else { p.text }))
                .width(Length::Fill)
        ]
        .spacing(6);
        if !done && let Some(m) = priority_marks(task.priority) {
            name = name.push(styled(m, weighted(ts::BODY_STRONG, 700)).color(c(p.cal_red_mark)));
        }
        let mut sub = row![].spacing(6).align_y(Alignment::Center);
        let mut any = false;
        let overdue = task.is_overdue(t.all_day, self.now);
        let when = if done {
            task.completed
                .map(|d| format!("Done {}", due_words(d, false, self.now, self.h24)))
        } else {
            task.due
                .map(|d| due_words(d, t.all_day, self.now, self.h24))
        };
        if let Some(w) = when {
            sub = sub.push(styled(w, ts::CAPTION).color(c(if overdue {
                p.cal_red_mark
            } else {
                p.text_muted
            })));
            any = true;
        }
        if t.recurring {
            sub = sub.push(icon("repeat", 12.0, c(p.text_muted)));
            any = true;
        }
        if !t.alarms.is_empty() && !done {
            sub = sub.push(icon("bell", 12.0, c(p.text_muted)));
            any = true;
        }
        if let Some(cal) = self.store.calendar(&t.calendar) {
            sub = sub.push(styled(cal.name.clone(), ts::CAPTION).color(c(p.text_faint)));
            any = true;
        }
        let mut text = column![name].spacing(0);
        if any {
            text = text.push(sub);
        }
        let body = button(text)
            .on_press(Message::OpenTask(t.id.clone()))
            .padding([4, 6])
            .width(Length::Fill)
            .style(button_style(p, Btn::MenuItem));
        row![tick, body].spacing(2).align_y(Alignment::Start).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colors::Tint;
    use crate::store::{InstanceId, Task};
    use crate::theme::CalColor;
    use icedcal_core::TodoStatus;

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    fn task(
        title: &str,
        due: Option<&str>,
        all_day: bool,
        status: TodoStatus,
        priority: Option<u8>,
    ) -> Instance {
        let at = due.map(dt).unwrap_or_default();
        Instance {
            id: InstanceId {
                entry: title.into(),
                rid: None,
            },
            rid: None,
            calendar: "c".into(),
            color: Tint::Named(CalColor::Green),
            title: title.into(),
            location: String::new(),
            description: String::new(),
            start: at,
            end: at,
            all_day,
            recurring: false,
            changed: false,
            rule_text: None,
            alarms: Vec::new(),
            task: Some(Task {
                due: due.map(dt),
                status,
                completed: (status == TodoStatus::Completed).then(|| dt("2026-12-12 10:00")),
                priority,
            }),
        }
    }

    #[test]
    fn tasks_of_a_day_keep_their_place_when_done() {
        use TodoStatus::*;
        let tasks = vec![
            task(
                "evening",
                Some("2026-12-13 18:00"),
                false,
                NeedsAction,
                None,
            ),
            task("low", Some("2026-12-13 00:00"), true, NeedsAction, Some(9)),
            task("high", Some("2026-12-13 00:00"), true, Completed, Some(1)),
            task(
                "other day",
                Some("2026-12-14 00:00"),
                true,
                NeedsAction,
                None,
            ),
            task("someday", None, true, NeedsAction, None),
        ];
        assert_eq!(on_day(&tasks, dt("2026-12-13 00:00").date()), [2, 1, 0]);
    }

    #[test]
    fn groups_and_order() {
        use TodoStatus::*;
        let now = dt("2026-12-13 12:00");
        let tasks = vec![
            task("later", Some("2026-12-20 00:00"), true, NeedsAction, None),
            task(
                "this morning",
                Some("2026-12-13 09:00"),
                false,
                NeedsAction,
                None,
            ),
            task(
                "tonight",
                Some("2026-12-13 18:00"),
                false,
                NeedsAction,
                None,
            ),
            task(
                "today, low",
                Some("2026-12-13 00:00"),
                true,
                NeedsAction,
                Some(9),
            ),
            task(
                "today, high",
                Some("2026-12-13 00:00"),
                true,
                InProcess,
                Some(1),
            ),
            task(
                "tomorrow",
                Some("2026-12-14 00:00"),
                true,
                NeedsAction,
                None,
            ),
            task("someday", None, true, NeedsAction, None),
            task(
                "yesterday",
                Some("2026-12-12 00:00"),
                true,
                NeedsAction,
                None,
            ),
            task("done", Some("2026-12-01 00:00"), true, Completed, None),
            task("dropped", None, true, Cancelled, None),
        ];
        let got: Vec<(Group, Vec<&str>)> = grouped(&tasks, now)
            .into_iter()
            .map(|(g, l)| (g, l.into_iter().map(|t| t.title.as_str()).collect()))
            .collect();
        assert_eq!(
            got,
            vec![
                (Group::Overdue, vec!["yesterday", "this morning"]),
                (Group::Today, vec!["today, high", "today, low", "tonight"]),
                (Group::Tomorrow, vec!["tomorrow"]),
                (Group::Upcoming, vec!["later"]),
                (Group::NoDate, vec!["someday"]),
                (Group::Done, vec!["done", "dropped"]),
            ]
        );
        assert_eq!(
            due_words(dt("2026-12-12 00:00"), true, now, true),
            "Yesterday"
        );
        assert_eq!(
            due_words(dt("2026-12-13 18:00"), false, now, true),
            "Today, 18:00"
        );
    }
}
