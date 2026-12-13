//! The Settings dialog: General (theme, week, clock, reminders), Accounts, Calendars. What it
//! changes goes into `config.toml`, except calendar colours and visibility, which are
//! kept with the calendars.

use iced::widget::{
    Column, button, column, container, pick_list, row, scrollable, space, text_input,
};
use iced::{Alignment, Background, Border, Color, Element, Length, Padding, Shadow, Task};

use crate::app::{App, Message};
use crate::colors::{self, Tint};
use crate::config::{self, AccountDef, ThemeOption, host_of};
use crate::dates::{WD_LONG, fmt_time};
use crate::reminders::{Reminder, Unit};
use crate::style::{self, Btn, c, icon, styled, weighted};
use crate::theme::{Palette, radius, text as ts};
use crate::widgets;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    General,
    Accounts,
    Calendars,
}

#[derive(Debug, Default)]
pub struct SettingsUi {
    pub tab: Tab,
    form: Option<AccountForm>,
    /// The account whose removal waits for a yes.
    confirm_remove: Option<String>,
    /// The calendar whose colour picker is open, and the hex field's text.
    color_open: Option<String>,
    hex: String,
}

#[derive(Debug, Default)]
struct AccountForm {
    /// The account being changed; `None` adds one.
    editing: Option<String>,
    name: String,
    url: String,
    username: String,
    password: String,
    show_password: bool,
    error: Option<String>,
}

#[derive(Debug, Clone)]
pub enum SetMsg {
    Tab(Tab),
    Close,
    Escape,
    Theme(ThemeOption),
    WeekStart(Weekday),
    Clock(bool),
    Notify(bool),
    /// The reminder for new events: all-day ones if `true`.
    DefaultReminder(bool, ReminderChoice),
    OpenConfig,
    NewAccount,
    EditAccount(String),
    Name(String),
    Url(String),
    Username(String),
    Password(String),
    ShowPassword,
    SaveAccount,
    CancelForm,
    AskRemove(Option<String>),
    Remove(String),
    SyncNow(String),
    ColorOpen(String),
    Color(String, Tint),
    Hex(String),
    Visible(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Weekday(usize);

impl std::fmt::Display for Weekday {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(WD_LONG[self.0])
    }
}

/// A default reminder in the list, or none.
#[derive(Debug, Clone, PartialEq)]
pub struct ReminderChoice {
    value: Option<Reminder>,
    label: String,
}

impl std::fmt::Display for ReminderChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

/// The usual defaults, with `current` added if it is something else.
fn reminder_choices(
    all_day: bool,
    current: Option<&Reminder>,
    h24: bool,
) -> (Vec<ReminderChoice>, ReminderChoice) {
    let usual: Vec<Reminder> = if all_day {
        [(0, 9), (1, 9), (1, 18), (2, 9), (7, 9)]
            .map(|(days, h)| Reminder::DayAt {
                days,
                minutes: h * 60,
            })
            .to_vec()
    } else {
        [
            (0, Unit::Minutes),
            (5, Unit::Minutes),
            (10, Unit::Minutes),
            (15, Unit::Minutes),
            (30, Unit::Minutes),
            (1, Unit::Hours),
            (2, Unit::Hours),
            (1, Unit::Days),
        ]
        .map(|(amount, unit)| Reminder::Before { amount, unit })
        .to_vec()
    };
    let choice = |r: Option<&Reminder>| ReminderChoice {
        value: r.cloned(),
        label: r.map_or("None".into(), |r| {
            r.describe(h24, chrono_tz::Tz::UTC, icedcal_core::Related::Start)
        }),
    };
    let mut list: Vec<ReminderChoice> = std::iter::once(choice(None))
        .chain(usual.iter().map(|r| choice(Some(r))))
        .collect();
    let selected = choice(current);
    if !list.contains(&selected) {
        list.push(selected.clone());
    }
    (list, selected)
}

const WIDTH: f32 = 640.0;
const LABEL_W: f32 = 168.0;

impl App {
    pub fn settings_update(&mut self, m: SetMsg) -> Task<Message> {
        let pal = self.palette();
        let hex_of = |app: &App, id: &str| {
            app.store
                .calendar(id)
                .map(|c| colors::hex(c.color.mark(pal)))
                .unwrap_or_default()
        };
        let open_hex = match &m {
            SetMsg::ColorOpen(id) => hex_of(self, id),
            _ => String::new(),
        };
        let Some(ui) = self.settings_ui.as_mut() else {
            return Task::none();
        };
        match m {
            SetMsg::Tab(t) => {
                ui.tab = t;
                ui.form = None;
                ui.confirm_remove = None;
                ui.color_open = None;
            }
            SetMsg::Close => self.settings_ui = None,
            SetMsg::Escape => {
                if ui.form.is_some() {
                    ui.form = None;
                } else if ui.confirm_remove.is_some() {
                    ui.confirm_remove = None;
                } else if ui.color_open.is_some() {
                    ui.color_open = None;
                } else {
                    self.settings_ui = None;
                }
            }
            SetMsg::Theme(t) => return self.update(Message::Theme(t.key)),
            SetMsg::WeekStart(Weekday(d)) => {
                self.config_or_say(|doc| config::set_week_start(doc, d))
            }
            SetMsg::Clock(h24) => self.config_or_say(|doc| config::set_clock(doc, h24)),
            SetMsg::Notify(on) => self.config_or_say(|doc| config::set_notify(doc, on)),
            SetMsg::DefaultReminder(all_day, choice) => self.config_or_say(|doc| {
                config::set_default_reminder(doc, all_day, choice.value.as_ref())
            }),
            SetMsg::OpenConfig => self.open_config(),
            SetMsg::NewAccount => {
                ui.confirm_remove = None;
                ui.form = Some(AccountForm::default());
            }
            SetMsg::EditAccount(id) => {
                ui.confirm_remove = None;
                if let Some(a) = self.accounts.iter().find(|a| a.id == id) {
                    let d = &a.def;
                    ui.form = Some(AccountForm {
                        editing: Some(id),
                        name: d.name.clone(),
                        url: d.url.clone(),
                        username: d.username.clone(),
                        password: d.password.clone(),
                        ..AccountForm::default()
                    });
                }
            }
            SetMsg::Name(s) => form(ui, |f| f.name = s),
            SetMsg::Url(s) => form(ui, |f| f.url = s),
            SetMsg::Username(s) => form(ui, |f| f.username = s),
            SetMsg::Password(s) => form(ui, |f| f.password = s),
            SetMsg::ShowPassword => form(ui, |f| f.show_password = !f.show_password),
            SetMsg::CancelForm => ui.form = None,
            SetMsg::SaveAccount => self.save_account(),
            SetMsg::AskRemove(id) => {
                ui.form = None;
                ui.confirm_remove = id;
            }
            SetMsg::Remove(id) => {
                ui.confirm_remove = None;
                let name = self
                    .accounts
                    .iter()
                    .find(|a| a.id == id)
                    .map(|a| a.def.name.clone())
                    .unwrap_or_default();
                match self.edit_config(|doc| config::remove_account(doc, &id)) {
                    Ok(()) => self.say(format!("{name} removed")),
                    Err(e) => self.say(e),
                }
            }
            SetMsg::SyncNow(id) => {
                if let Some(a) = self.accounts.iter_mut().find(|a| a.id == id) {
                    a.error = None;
                }
                return self.sync_account(&id);
            }
            SetMsg::ColorOpen(id) => {
                if ui.color_open.as_deref() == Some(id.as_str()) {
                    ui.color_open = None;
                } else {
                    ui.hex = open_hex;
                    ui.color_open = Some(id);
                }
            }
            SetMsg::Color(id, tint) => {
                ui.hex = colors::hex(tint.mark(pal));
                self.set_calendar_color(&id, tint);
            }
            SetMsg::Hex(s) => {
                ui.hex = s.clone();
                let full = s.trim().trim_start_matches('#').len() >= 6;
                if let (Some(id), Some(rgb), true) =
                    (ui.color_open.clone(), colors::parse_hex(&s), full)
                {
                    self.set_calendar_color(&id, Tint::Rgb(rgb));
                }
            }
            SetMsg::Visible(id) => return self.update(Message::ToggleCalendar(id)),
        }
        Task::none()
    }

    fn config_or_say(&mut self, f: impl FnOnce(&mut toml_edit::DocumentMut)) {
        if let Err(e) = self.edit_config(f) {
            self.say(e);
        }
    }

    fn set_calendar_color(&mut self, id: &str, tint: Tint) {
        self.store.set_color(id, tint);
        if let Some(acc) = self.store.calendar(id).and_then(|c| c.account.clone()) {
            self.pending_now.push(acc);
        }
        self.refresh();
    }

    fn save_account(&mut self) {
        let Some(f) = self.settings_ui.as_mut().and_then(|u| u.form.as_mut()) else {
            return;
        };
        let url = f.url.trim().to_string();
        let parsed = url::Url::parse(&url);
        let problem = if url.is_empty() {
            Some("Enter the server address.")
        } else if !parsed
            .as_ref()
            .is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host().is_some())
        {
            Some("The server address should start with https://.")
        } else if f.username.trim().is_empty() {
            Some("Enter the username.")
        } else {
            None
        };
        if let Some(p) = problem {
            f.error = Some(p.into());
            return;
        }
        let def = AccountDef {
            name: if f.name.trim().is_empty() {
                host_of(&url)
            } else {
                f.name.trim().to_string()
            },
            url,
            username: f.username.trim().to_string(),
            password: f.password.clone(),
        };
        let editing = f.editing.clone();
        if self
            .accounts
            .iter()
            .any(|a| a.id == def.id() && Some(&a.id) != editing.as_ref())
        {
            if let Some(f) = self.settings_ui.as_mut().and_then(|u| u.form.as_mut()) {
                f.error = Some("This account is already set up.".into());
            }
            return;
        }
        let id = def.id();
        match self.edit_config(|doc| config::put_account(doc, editing.as_deref(), &def)) {
            Ok(()) => {
                if let Some(u) = self.settings_ui.as_mut() {
                    u.form = None;
                }
                // A changed password or address: try again now.
                if let Some(a) = self.accounts.iter_mut().find(|a| a.id == id) {
                    a.error = None;
                }
                self.pending_now.push(id);
            }
            Err(e) => {
                if let Some(f) = self.settings_ui.as_mut().and_then(|u| u.form.as_mut()) {
                    f.error = Some(e);
                }
            }
        }
    }

    fn open_config(&mut self) {
        let Some(path) = self.config_file.path.clone() else {
            self.say("The demo keeps its settings in memory.");
            return;
        };
        let opener = if cfg!(target_os = "macos") {
            std::process::Command::new("open").arg(&path).spawn()
        } else if cfg!(windows) {
            std::process::Command::new("cmd")
                .args(["/C", "start", ""])
                .arg(&path)
                .spawn()
        } else {
            std::process::Command::new("xdg-open").arg(&path).spawn()
        };
        if opener.is_err() {
            self.say(format!("Open {} in a text editor.", path.display()));
        }
    }

    // -- view -------------------------------------------------------------------------

    pub fn settings_view(&self, p: &'static Palette) -> Element<'_, Message> {
        let ui = self.settings_ui.as_ref().expect("settings are open");
        let tabs = widgets::segmented(
            p,
            &[
                ("General", SetMsg::Tab(Tab::General), 88.0),
                ("Accounts", SetMsg::Tab(Tab::Accounts), 96.0),
                ("Calendars", SetMsg::Tab(Tab::Calendars), 104.0),
            ],
            Some(match ui.tab {
                Tab::General => 0,
                Tab::Accounts => 1,
                Tab::Calendars => 2,
            }),
        );
        let body = match ui.tab {
            Tab::General => self.general(p),
            Tab::Accounts => self.accounts_tab(p, ui),
            Tab::Calendars => self.calendars_tab(p, ui),
        };
        let dialog = column![
            row![
                styled("Settings", ts::HEADING),
                space::horizontal(),
                widgets::icon_button(p, "x", "Close", Some(SetMsg::Close), false)
            ]
            .align_y(Alignment::Center)
            .padding(Padding {
                top: 8.0,
                right: 8.0,
                bottom: 0.0,
                left: 16.0
            })
            .height(48),
            container(tabs).padding(Padding {
                top: 4.0,
                right: 16.0,
                bottom: 12.0,
                left: 16.0
            }),
            style::hairline(c(p.line), true),
            scrollable(container(body).padding(16).width(Length::Fill))
                .height(Length::Shrink)
                .style(style::scrollable_style(p)),
        ];
        Element::from(
            container(dialog)
                .width(WIDTH)
                .max_height(620)
                .style(style::panel(p, true)),
        )
        .map(Message::Settings)
    }

    fn general(&self, p: &'static Palette) -> Element<'_, SetMsg> {
        let muted = c(p.text_muted);
        let options = self.config.theme_options();
        let chosen = options.iter().find(|o| o.key == self.theme).cloned();
        let field =
            |label: &'static str, control: Element<'static, SetMsg>| -> Element<'static, SetMsg> {
                row![
                    container(styled(label, ts::BODY_STRONG))
                        .width(LABEL_W)
                        .padding([6, 0]),
                    control
                ]
                .align_y(Alignment::Start)
                .into()
            };
        let theme_pick: Element<'static, SetMsg> = column![
            pick_list(options, chosen, SetMsg::Theme)
                .font(style::sans(400))
                .text_size(14)
                .padding([6, 10])
                .width(240)
                .style(style::pick_list_style(p, false))
                .menu_style(style::menu_style(p)),
            row![
                styled("Make your own in config.toml.", ts::CAPTION).color(muted),
                button(styled("Open config.toml", weighted(ts::CAPTION, 600)))
                    .on_press(SetMsg::OpenConfig)
                    .padding([0, 4])
                    .style(style::button_style(p, Btn::Ghost)),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        ]
        .spacing(6)
        .into();
        let days: Vec<Weekday> = [0, 6, 5].into_iter().map(Weekday).collect();
        let week = pick_list(days, Some(Weekday(self.week_start)), SetMsg::WeekStart)
            .font(style::sans(400))
            .text_size(14)
            .padding([6, 10])
            .width(240)
            .style(style::pick_list_style(p, false))
            .menu_style(style::menu_style(p));
        let clock = widgets::segmented(
            p,
            &[
                ("24-hour", SetMsg::Clock(true), 88.0),
                ("12-hour", SetMsg::Clock(false), 88.0),
            ],
            Some(if self.h24 { 0 } else { 1 }),
        );
        let defaults = &self.config.reminders;
        let reminder_pick = |all_day: bool, label: &'static str| -> Element<'static, SetMsg> {
            let (list, selected) = reminder_choices(all_day, defaults.for_event(all_day), self.h24);
            column![
                styled(label, ts::CAPTION).color(muted),
                pick_list(list, Some(selected), move |c| SetMsg::DefaultReminder(
                    all_day, c
                ))
                .font(style::sans(400))
                .text_size(14)
                .padding([6, 10])
                .width(240)
                .style(style::pick_list_style(p, false))
                .menu_style(style::menu_style(p)),
            ]
            .spacing(4)
            .into()
        };
        let notify_help = if self.demo {
            "In the demo, reminders show in the window."
        } else {
            "While IcedCal is open. Other apps that sync the same calendars remind you too."
        };
        let reminder_settings: Element<'static, SetMsg> = column![
            column![
                widgets::switch(p, "Show notifications", defaults.notify, SetMsg::Notify),
                styled(notify_help, ts::CAPTION).color(muted),
            ]
            .spacing(4),
            reminder_pick(false, "New events"),
            reminder_pick(true, "New all-day events"),
        ]
        .spacing(12)
        .into();
        let mut col = column![
            field("Theme", theme_pick),
            field("Week starts on", week.into()),
            field("Time", clock),
            field("Reminders", reminder_settings),
        ]
        .spacing(16);
        if !self.config.problems.is_empty() {
            let mut list = Column::new().spacing(4).push(
                row![
                    icon("info", 16.0, c(p.text)),
                    styled(
                        "config.toml has mistakes; the rest of it is in use",
                        ts::BODY_STRONG
                    )
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
            for problem in &self.config.problems {
                list = list.push(
                    container(styled(problem.clone(), ts::SMALL)).padding(Padding {
                        left: 24.0,
                        ..Padding::ZERO
                    }),
                );
            }
            col = col.push(
                container(list)
                    .padding(12)
                    .width(Length::Fill)
                    .style(note_box(p)),
            );
        }
        if self.demo {
            col = col.push(
                styled(
                    "This is the demo: changes last until you quit.",
                    ts::CAPTION,
                )
                .color(muted),
            );
        }
        col.into()
    }

    fn accounts_tab<'a>(&'a self, p: &'static Palette, ui: &'a SettingsUi) -> Element<'a, SetMsg> {
        let muted = c(p.text_muted);
        let mut col = Column::new().spacing(12);
        if self.demo {
            col = col.push(
                container(styled(
                    "Accounts are off in the demo. Run IcedCal without --demo to sync calendars.",
                    ts::BODY,
                ))
                .padding(12)
                .width(Length::Fill)
                .style(note_box(p)),
            );
        }
        if self.accounts.is_empty() && ui.form.is_none() {
            col = col.push(styled("Add a CalDAV account to see and edit its calendars here. Fastmail, iCloud, Nextcloud, Radicale and most other calendar servers speak CalDAV.", ts::BODY).color(muted));
        }
        for a in &self.accounts {
            if ui
                .form
                .as_ref()
                .is_some_and(|f| f.editing.as_deref() == Some(a.id.as_str()))
            {
                col = col.push(account_form(p, ui.form.as_ref().expect("checked")));
                continue;
            }
            let status: Element<'_, SetMsg> = if a.syncing {
                styled("Syncing…", ts::CAPTION).color(muted).into()
            } else if let Some(e) = &a.error {
                row![
                    icon("info", 14.0, c(p.cal_red_mark)),
                    styled(e.clone(), weighted(ts::CAPTION, 600))
                ]
                .spacing(6)
                .align_y(Alignment::Center)
                .into()
            } else if let Some(t) = a.last_sync {
                styled(format!("Synced at {}", fmt_time(t, self.h24)), ts::CAPTION)
                    .color(muted)
                    .into()
            } else {
                styled("Not synced yet", ts::CAPTION).color(muted).into()
            };
            let cals = self
                .store
                .calendars
                .iter()
                .filter(|c| c.account.as_deref() == Some(a.id.as_str()))
                .count();
            let detail = format!(
                "{} · {}{}",
                if a.def.username.is_empty() {
                    "no username".into()
                } else {
                    a.def.username.clone()
                },
                host_of(&a.def.url),
                match cals {
                    0 => String::new(),
                    1 => " · 1 calendar".into(),
                    n => format!(" · {n} calendars"),
                }
            );
            let card = row![
                column![
                    styled(a.def.name.clone(), ts::BODY_STRONG),
                    styled(detail, ts::CAPTION).color(muted),
                    status,
                ]
                .spacing(2)
                .width(Length::Fill),
                widgets::icon_button_sm(
                    p,
                    "repeat",
                    "Sync now",
                    (!a.syncing && !self.demo).then(|| SetMsg::SyncNow(a.id.clone())),
                    false
                ),
                widgets::icon_button_sm(
                    p,
                    "pencil",
                    "Edit",
                    Some(SetMsg::EditAccount(a.id.clone())),
                    false
                ),
                widgets::icon_button_sm(
                    p,
                    "trash",
                    "Remove",
                    Some(SetMsg::AskRemove(Some(a.id.clone()))),
                    false
                ),
            ]
            .spacing(2)
            .align_y(Alignment::Center);
            let mut block = Column::new().push(card);
            if ui.confirm_remove.as_deref() == Some(a.id.as_str()) {
                block = block.push(
                    container(
                        column![
                            styled(format!("Remove {}? Its calendars leave this computer; nothing changes on the server.", a.def.name), ts::BODY),
                            row![
                                space::horizontal(),
                                widgets::text_button(p, Btn::Quiet, None, "Cancel", None, Some(SetMsg::AskRemove(None))),
                                widgets::text_button(p, Btn::Danger, None, "Remove", None, Some(SetMsg::Remove(a.id.clone()))),
                            ]
                            .spacing(8),
                        ]
                        .spacing(12),
                    )
                    .padding(Padding { top: 12.0, ..Padding::ZERO }),
                );
            }
            col = col.push(
                container(block)
                    .padding(12)
                    .width(Length::Fill)
                    .style(card_box(p)),
            );
        }
        match &ui.form {
            Some(f) if f.editing.is_none() => col = col.push(account_form(p, f)),
            None => {
                col = col.push(row![widgets::text_button(
                    p,
                    Btn::Quiet,
                    Some("plus"),
                    "Add account",
                    None,
                    Some(SetMsg::NewAccount)
                )]);
            }
            _ => {}
        }
        col.into()
    }

    fn calendars_tab<'a>(&'a self, p: &'static Palette, ui: &'a SettingsUi) -> Element<'a, SetMsg> {
        let muted = c(p.text_muted);
        let mut groups: Vec<(String, Option<&str>)> = vec![("On this computer".into(), None)];
        groups.extend(
            self.accounts
                .iter()
                .map(|a| (a.def.name.clone(), Some(a.id.as_str()))),
        );
        let mut col = Column::new().spacing(20);
        for (title, account) in groups {
            let cals: Vec<_> = self
                .store
                .calendars
                .iter()
                .filter(|c| c.account.as_deref() == account)
                .collect();
            let mut g = Column::new().spacing(2).push(
                container(styled(title, ts::LABEL).color(muted)).padding(Padding {
                    bottom: 4.0,
                    ..Padding::ZERO
                }),
            );
            if cals.is_empty() {
                g = g.push(
                    styled(
                        if account.is_some() {
                            "No calendars yet."
                        } else {
                            "None."
                        },
                        ts::BODY,
                    )
                    .color(muted),
                );
            }
            for cal in cals {
                let open = ui.color_open.as_deref() == Some(cal.id.as_str());
                let dot = button(container(style::swatch(p, cal.color, 14.0)).center(28))
                    .padding(0)
                    .on_press(SetMsg::ColorOpen(cal.id.clone()))
                    .style(style::button_style(p, Btn::Icon { active: open }));
                let mut name = row![styled(cal.name.clone(), ts::BODY)]
                    .spacing(8)
                    .align_y(Alignment::Center);
                if cal.read_only {
                    name = name.push(styled("read-only", ts::CAPTION).color(muted));
                }
                let line = row![
                    widgets::tip(p, dot, "Colour"),
                    container(name).width(Length::Fill),
                    widgets::icon_button_sm(
                        p,
                        if cal.visible { "eye" } else { "eye-off" },
                        if cal.visible { "Hide" } else { "Show" },
                        Some(SetMsg::Visible(cal.id.clone())),
                        false,
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center);
                g = g.push(line);
                if open {
                    g = g.push(color_picker(p, &cal.id, cal.color, &ui.hex));
                }
            }
            col = col.push(g);
        }
        col.into()
    }
}

fn form(ui: &mut SettingsUi, f: impl FnOnce(&mut AccountForm)) {
    if let Some(form) = ui.form.as_mut() {
        f(form);
        form.error = None;
    }
}

fn account_form<'a>(p: &'static Palette, f: &'a AccountForm) -> Element<'a, SetMsg> {
    let label = |s: &'static str| styled(s, ts::LABEL).color(c(p.text_muted));
    let input = |placeholder: &'static str, value: &'a str, on: fn(String) -> SetMsg| {
        text_input(placeholder, value)
            .on_input(on)
            .on_submit(SetMsg::SaveAccount)
            .size(14)
            .padding([6, 10])
            .style(style::text_input_style(p, false))
    };
    let password = row![
        input("Password or app password", &f.password, SetMsg::Password).secure(!f.show_password),
        widgets::icon_button(
            p,
            if f.show_password { "eye-off" } else { "eye" },
            if f.show_password { "Hide" } else { "Show" },
            Some(SetMsg::ShowPassword),
            false
        ),
    ]
    .spacing(4)
    .align_y(Alignment::Center);
    let mut col = column![
        styled(
            if f.editing.is_some() {
                "Edit account"
            } else {
                "New account"
            },
            ts::BODY_STRONG
        ),
        column![
            label("Name"),
            input("Shown in the sidebar", &f.name, SetMsg::Name)
        ]
        .spacing(4),
        column![
            label("Server"),
            input("https://caldav.example.com/", &f.url, SetMsg::Url)
        ]
        .spacing(4),
        row![
            column![label("Username"), input("", &f.username, SetMsg::Username)]
                .spacing(4)
                .width(Length::FillPortion(1)),
            column![label("Password"), password]
                .spacing(4)
                .width(Length::FillPortion(1)),
        ]
        .spacing(12),
        styled(
            "The password is saved in config.toml as plain text.",
            ts::CAPTION
        )
        .color(c(p.text_muted)),
    ]
    .spacing(12);
    if let Some(e) = &f.error {
        col = col.push(
            row![
                icon("info", 16.0, c(p.cal_red_mark)),
                styled(e.clone(), weighted(ts::BODY, 600))
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
    }
    col = col.push(
        row![
            space::horizontal(),
            widgets::text_button(
                p,
                Btn::Quiet,
                None,
                "Cancel",
                None,
                Some(SetMsg::CancelForm)
            ),
            widgets::text_button(
                p,
                Btn::Primary,
                None,
                if f.editing.is_some() { "Save" } else { "Add" },
                None,
                Some(SetMsg::SaveAccount)
            ),
        ]
        .spacing(8),
    );
    container(col)
        .padding(12)
        .width(Length::Fill)
        .style(card_box(p))
        .into()
}

/// The six design colours, which each theme tunes, then a few more, then any colour.
fn color_picker<'a>(
    p: &'static Palette,
    cal: &str,
    current: Tint,
    hex: &str,
) -> Element<'a, SetMsg> {
    let mut dots = row![].spacing(4).align_y(Alignment::Center);
    let choices = Tint::NAMED
        .into_iter()
        .chain(colors::EXTRA.iter().filter_map(|h| Tint::parse(h)));
    for t in choices {
        let chosen = t == current;
        let mark = c(t.mark(p));
        let ring = c(p.text);
        let dot = button(space().width(18).height(18))
            .padding(0)
            .on_press(SetMsg::Color(cal.to_string(), t))
            .style(move |_, status| {
                let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
                button::Style {
                    background: Some(Background::Color(mark)),
                    text_color: Color::TRANSPARENT,
                    border: Border {
                        color: if chosen || hovered {
                            ring
                        } else {
                            Color::TRANSPARENT
                        },
                        width: if chosen { 2.0 } else { 1.0 },
                        radius: radius::FULL.into(),
                    },
                    shadow: Shadow::default(),
                    snap: true,
                }
            });
        let label: &'static str = match t {
            Tint::Named(_) => "A theme colour",
            Tint::Rgb(_) => "A fixed colour",
        };
        dots = dots.push(widgets::tip(p, container(dot).center(26), label));
    }
    let valid = colors::parse_hex(hex).is_some();
    let field = text_input("#a7c080", hex)
        .on_input(SetMsg::Hex)
        .font(style::mono(500))
        .size(13)
        .padding([4, 8])
        .width(96)
        .style(style::text_input_style(p, !valid && !hex.is_empty()));
    container(
        column![
            dots,
            row![
                styled("Any colour", ts::CAPTION).color(c(p.text_muted)),
                field
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(8),
    )
    .padding(Padding {
        top: 4.0,
        right: 0.0,
        bottom: 8.0,
        left: 36.0,
    })
    .into()
}

fn card_box(p: &'static Palette) -> impl Fn(&iced::Theme) -> container::Style {
    move |_| container::Style {
        border: Border {
            color: c(p.line_strong),
            width: 1.0,
            radius: radius::MD.into(),
        },
        ..container::Style::default()
    }
}

fn note_box(p: &'static Palette) -> impl Fn(&iced::Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(c(p.surface_raised))),
        border: Border {
            color: c(p.line_strong),
            width: 1.0,
            radius: radius::MD.into(),
        },
        ..container::Style::default()
    }
}
