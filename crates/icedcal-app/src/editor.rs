//! The event form: a working copy of one event that is handed back on Save.

use std::fmt;

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime};
use iced::widget::{
    Id, button, column, container, pick_list, row, scrollable, space, text_editor, text_input,
};
use iced::{Alignment, Element, Length, Padding};

use crate::dates::{
    WD_LETTER, WD_LONG, add_days, add_months, at_minutes, day_diff, first_of_month, fmt_date,
    fmt_minutes, minutes_of, parse_time, start_of_day, wd,
};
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ends {
    Never,
    Until,
    Count,
}

pub struct Editor {
    /// The occurrence being edited; `None` for a new event.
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
    interval_text: String,
    count_text: String,
    open_date: Option<DateTarget>,
    picker_month: NaiveDate,
    pub h24: bool,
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
    ) -> Self {
        let custom = match &rule {
            RuleState::Rule(r) => Preset::of(Some(r), start.date()) == Preset::Custom,
            _ => false,
        };
        let mut e = Editor {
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
            interval_text: String::new(),
            count_text: String::new(),
            open_date: None,
            picker_month: first_of_month(start.date()),
            h24,
        };
        e.sync_texts();
        e
    }

    pub fn is_new(&self) -> bool {
        self.target.is_none()
    }

    /// The range ends before it starts and cannot be saved.
    pub fn is_bad(&self) -> bool {
        if self.all_day {
            self.end <= self.start
        } else {
            self.end < self.start
        }
    }

    pub fn rule_changed(&self) -> bool {
        self.rule != self.original_rule
    }

    pub fn description_text(&self) -> String {
        let t = self.description.text();
        t.strip_suffix('\n').unwrap_or(&t).to_string()
    }

    fn sync_texts(&mut self) {
        self.from_text = fmt_minutes(minutes_of(self.start), self.h24);
        self.to_text = fmt_minutes(minutes_of(self.end), self.h24);
        if let RuleState::Rule(r) = &self.rule {
            self.interval_text = r.interval.to_string();
            self.count_text = r.count.unwrap_or(10).to_string();
        }
    }

    fn last_day(&self) -> NaiveDate {
        if self.all_day {
            add_days(self.end.date(), -1).max(self.start.date())
        } else {
            self.end.date()
        }
    }

    fn set_start_time(&mut self, m: i64) {
        let len = self.end - self.start;
        self.start = at_minutes(self.start.date(), m);
        self.end = self.start + len;
    }

    fn set_end_time(&mut self, m: i64) {
        let mut end = at_minutes(self.end.date(), m);
        if end <= self.start && self.start.date() == self.end.date() {
            end += Duration::days(1);
        }
        self.end = end;
    }

    /// Turn typed times into values; unreadable text goes back to what it was.
    fn commit_times(&mut self) {
        if !self.all_day {
            if let Some(m) = parse_time(&self.from_text)
                && m != minutes_of(self.start)
            {
                self.set_start_time(m);
            }
            if let Some(m) = parse_time(&self.to_text)
                && m != minutes_of(self.end)
            {
                self.set_end_time(m);
            }
        }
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
            EditorMsg::FromText(t) => self.from_text = t,
            EditorMsg::ToText(t) => self.to_text = t,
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
                self.all_day = on;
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
            EditorMsg::Save => {
                return if self.is_bad() {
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
                if self.is_new() {
                    "New event"
                } else {
                    "Edit event"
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
        let bad = self.is_bad();
        let from_bad = parse_time(&self.from_text).is_none();
        let to_bad = parse_time(&self.to_text).is_none() || bad;
        let mut when = row![wide(
            "Starts",
            date_btn(DateTarget::Start, self.start.date())
        )]
        .spacing(8)
        .align_y(Alignment::End);
        if !self.all_day {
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
        when = when
            .push(wide("Ends", date_btn(DateTarget::End, self.last_day())))
            .push(widgets::switch(
                p,
                "All day",
                self.all_day,
                EditorMsg::AllDay,
            ));

        let mut body = column![title, when].spacing(12);
        if matches!(self.open_date, Some(DateTarget::Start | DateTarget::End)) {
            body = body.push(self.picker(p, today));
        }
        if bad {
            body = body.push(
                row![
                    icon("info", 14.0, c(p.text)),
                    styled(
                        "The event ends before it starts.",
                        weighted(ts::CAPTION, 600)
                    )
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
        // Read-only calendars take no new events; the event's own stays listed.
        let cals: Vec<CalChoice> = calendars
            .iter()
            .filter(|c| !c.read_only || c.id == self.calendar)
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
        body = body.push(
            row![
                field("Repeat", repeat.into()),
                field("Calendar", calendar.into())
            ]
            .spacing(12),
        );

        if self.custom
            && let RuleState::Rule(r) = &self.rule
        {
            body = body.push(self.recurrence(p, r, today));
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
        body = body.push(field("Location", location.into()));
        body = body.push(field(
            "Description",
            text_editor(&self.description)
                .placeholder("Notes, agenda, links")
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
