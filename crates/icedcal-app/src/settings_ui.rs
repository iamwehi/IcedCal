//! The Settings dialog: General (theme, week, clock, reminders), Accounts, Calendars. What it
//! changes goes into `config.toml`, except calendars (their names, colours, visibility),
//! which are kept with the calendars and, for an account's, on its server.

use iced::widget::{
    Column, Id, button, column, container, operation, pick_list, row, scrollable, space, text_input,
};
use iced::{Alignment, Background, Border, Color, Element, Length, Padding, Shadow, Task};

use crate::app::{App, Message};
use crate::colors::{self, Tint};
use crate::config::{self, AccountDef, ThemeOption, host_of};
use crate::dates::{WD_LONG, fmt_time};
use crate::reminders::{Reminder, Unit};
use crate::store::{Calendar, remote_calendar_id};
use crate::style::{self, Btn, c, icon, styled, weighted};
use crate::sync;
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
    /// The form for a new calendar.
    new_cal: Option<CalendarForm>,
    /// The calendar being renamed, and its name so far.
    renaming: Option<(String, String)>,
    /// The calendar whose deletion waits for a yes.
    confirm_delete: Option<String>,
    /// Calendars being deleted on their server.
    deleting: Vec<String>,
    /// Why a calendar could not be deleted: (calendar, reason).
    cal_error: Option<(String, String)>,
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
    /// Asking the server whether the address and login work.
    checking: bool,
    /// The check failed; the account can still be saved as it is.
    failed: bool,
}

#[derive(Debug)]
struct CalendarForm {
    name: String,
    place: Place,
    holds: Holds,
    color: Tint,
    /// Waiting for the server to make it.
    busy: bool,
    error: Option<String>,
}

impl SettingsUi {
    /// A calendar's name is being changed.
    pub fn renaming(&self) -> bool {
        self.renaming.is_some()
    }
}

/// Where a new calendar goes: this computer, or an account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    account: Option<String>,
    label: String,
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

/// What a new calendar takes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Holds {
    #[default]
    Both,
    Events,
    Tasks,
}

impl Holds {
    fn events(self) -> bool {
        self != Holds::Tasks
    }

    fn todos(self) -> bool {
        self != Holds::Events
    }
}

/// A server's answer to making a calendar.
#[derive(Debug, Clone)]
pub struct Made {
    account: String,
    name: String,
    color: Tint,
    holds: Holds,
    /// Its address.
    result: Result<String, String>,
}

/// A server's answer to deleting a calendar.
#[derive(Debug, Clone)]
pub struct Deleted {
    account: String,
    calendar: String,
    href: String,
    result: Result<(), String>,
}

const NEW_CAL_ID: &str = "settings-new-calendar";
const RENAME_ID: &str = "settings-rename-calendar";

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
    /// Save the account although the server check failed.
    SaveAnyway,
    Checked(AccountDef, Result<usize, String>),
    CancelForm,
    AskRemove(Option<String>),
    Remove(String),
    SyncNow(String),
    ColorOpen(String),
    Color(String, Tint),
    Hex(String),
    Visible(String),
    NewCalendar,
    CalName(String),
    CalPlace(Place),
    CalHolds(Holds),
    CalColor(Tint),
    CreateCalendar,
    CancelCalendar,
    Rename(String),
    RenameText(String),
    RenameSave,
    RenameCancel,
    AskDelete(Option<String>),
    Delete(String),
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
                ui.new_cal = None;
                ui.renaming = None;
                ui.confirm_delete = None;
            }
            SetMsg::Close => self.settings_ui = None,
            SetMsg::Escape => {
                if ui.form.is_some() {
                    ui.form = None;
                } else if ui.renaming.is_some() {
                    ui.renaming = None;
                } else if ui.confirm_delete.is_some() {
                    ui.confirm_delete = None;
                } else if ui.new_cal.is_some() {
                    ui.new_cal = None;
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
            SetMsg::SaveAccount => return self.save_account(true),
            SetMsg::SaveAnyway => return self.save_account(false),
            SetMsg::Checked(def, result) => return self.account_checked(def, result),
            SetMsg::AskRemove(id) => {
                ui.form = None;
                ui.confirm_remove = id;
            }
            SetMsg::Remove(id) => {
                ui.confirm_remove = None;
                ui.new_cal = None;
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
            SetMsg::NewCalendar => {
                ui.tab = Tab::Calendars;
                ui.renaming = None;
                ui.confirm_delete = None;
                ui.color_open = None;
                let place = self
                    .places()
                    .into_iter()
                    .next()
                    .expect("this computer is always a place");
                let used: Vec<Tint> = self.store.calendars.iter().map(|c| c.color).collect();
                let color = Tint::NAMED
                    .into_iter()
                    .find(|t| !t.is_grey() && !used.contains(t))
                    .unwrap_or(Tint::NAMED[self.store.calendars.len() % 5]);
                let Some(ui) = self.settings_ui.as_mut() else {
                    return Task::none();
                };
                ui.new_cal = Some(CalendarForm {
                    name: String::new(),
                    place,
                    holds: Holds::Both,
                    color,
                    busy: false,
                    error: None,
                });
                return operation::focus(NEW_CAL_ID);
            }
            SetMsg::CalName(s) => cal_form(ui, |f| f.name = s),
            SetMsg::CalPlace(p) => cal_form(ui, |f| f.place = p),
            SetMsg::CalHolds(h) => cal_form(ui, |f| f.holds = h),
            SetMsg::CalColor(t) => cal_form(ui, |f| f.color = t),
            SetMsg::CancelCalendar => {
                // One on its way to a server arrives anyway; only the form goes.
                ui.new_cal = None;
            }
            SetMsg::CreateCalendar => return self.create_calendar(),
            SetMsg::Rename(id) => {
                let name = self
                    .store
                    .calendar(&id)
                    .map(|c| c.name.clone())
                    .unwrap_or_default();
                let Some(ui) = self.settings_ui.as_mut() else {
                    return Task::none();
                };
                ui.confirm_delete = None;
                ui.color_open = None;
                ui.renaming = Some((id, name));
                return operation::focus(RENAME_ID);
            }
            SetMsg::RenameText(s) => {
                if let Some((_, name)) = ui.renaming.as_mut() {
                    *name = s;
                }
            }
            SetMsg::RenameCancel => ui.renaming = None,
            SetMsg::RenameSave => {
                if let Some((id, name)) = ui.renaming.take() {
                    let name = name.trim();
                    if !name.is_empty() {
                        self.store.rename_calendar(&id, name);
                        if let Some(acc) = self.store.calendar(&id).and_then(|c| c.account.clone())
                        {
                            self.pending_now.push(acc);
                        }
                        self.refresh();
                    }
                }
            }
            SetMsg::AskDelete(id) => {
                ui.renaming = None;
                ui.color_open = None;
                ui.cal_error = None;
                ui.confirm_delete = id;
            }
            SetMsg::Delete(id) => return self.delete_calendar(&id),
        }
        Task::none()
    }

    /// Where a new calendar can go: this computer, then each account.
    fn places(&self) -> Vec<Place> {
        std::iter::once(Place {
            account: None,
            label: "On this computer".into(),
        })
        .chain(self.accounts.iter().map(|a| Place {
            account: Some(a.id.clone()),
            label: a.def.name.clone(),
        }))
        .collect()
    }

    fn create_calendar(&mut self) -> Task<Message> {
        let Some(f) = self.settings_ui.as_mut().and_then(|u| u.new_cal.as_mut()) else {
            return Task::none();
        };
        if f.busy {
            return Task::none();
        }
        let name = f.name.trim().to_string();
        if name.is_empty() {
            f.error = Some("Enter a name.".into());
            return Task::none();
        }
        let (color, holds) = (f.color, f.holds);
        let Some(account) = f.place.account.clone() else {
            let mut cal = Calendar::local(&uuid::Uuid::new_v4().to_string(), &name, color);
            cal.events = holds.events();
            cal.todos = holds.todos();
            self.store.add_calendar(cal);
            if let Some(u) = self.settings_ui.as_mut() {
                u.new_cal = None;
            }
            self.say(format!("{name} added"));
            self.refresh();
            return Task::none();
        };
        let Some(def) = self
            .accounts
            .iter()
            .find(|a| a.id == account)
            .map(|a| a.def.clone())
        else {
            f.error = Some("That account is no longer set up.".into());
            return Task::none();
        };
        f.busy = true;
        f.error = None;
        let new = icedcal_core::caldav::NewCalendar {
            display_name: name.clone(),
            color: Some(sync::server_color(color)),
            description: None,
            // Both: what the server makes by default, which is both on most servers;
            // some refuse to be told.
            components: match holds {
                Holds::Both => vec![],
                Holds::Events => vec![icedcal_core::ItemKind::Event],
                Holds::Tasks => vec![icedcal_core::ItemKind::Todo],
            },
        };
        Task::perform(sync::create_calendar(def, new), move |result| {
            Message::CalendarMade(Box::new(Made {
                account: account.clone(),
                name: name.clone(),
                color,
                holds,
                result,
            }))
        })
    }

    /// The server made a calendar, or could not.
    pub(crate) fn calendar_made(&mut self, m: Made) -> Task<Message> {
        let form = self
            .settings_ui
            .as_mut()
            .and_then(|u| u.new_cal.as_mut())
            .filter(|f| f.busy && f.name.trim() == m.name);
        let href = match m.result {
            Ok(href) => href,
            Err(e) => {
                match form {
                    Some(f) => {
                        f.busy = false;
                        f.error = Some(e);
                    }
                    None => self.say(format!("{} could not be made: {e}", m.name)),
                }
                return Task::none();
            }
        };
        if form.is_some()
            && let Some(u) = self.settings_ui.as_mut()
        {
            u.new_cal = None;
        }
        let Some(a) = self.accounts.iter_mut().find(|a| a.id == m.account) else {
            return Task::none(); // removed meanwhile
        };
        let where_ = a.def.name.clone();
        if a.syncing {
            // That sync may have listed the calendars before this one was made, and
            // would take it away again: it shows after the next one.
            a.again = true;
        } else {
            self.store.add_calendar(Calendar {
                id: remote_calendar_id(&m.account, &href),
                account: Some(m.account.clone()),
                href: Some(href),
                // The server has the colour already; keep the theme's own here.
                color_pinned: true,
                events: m.holds.events(),
                todos: m.holds.todos(),
                ..Calendar::local("", &m.name, m.color)
            });
            self.pending_now.push(m.account);
        }
        self.say(format!("{} added to {where_}", m.name));
        self.refresh();
        Task::none()
    }

    fn delete_calendar(&mut self, id: &str) -> Task<Message> {
        if let Some(u) = self.settings_ui.as_mut() {
            u.confirm_delete = None;
        }
        let Some(cal) = self.store.calendar(id).cloned() else {
            return Task::none();
        };
        let writable_left = self
            .store
            .calendars
            .iter()
            .any(|c| c.id != cal.id && !c.read_only);
        if !writable_left {
            self.say("Keep one calendar you can add to. Make another one first.");
            return Task::none();
        }
        match (&cal.account, &cal.href) {
            (Some(account), Some(href)) => {
                let Some(def) = self
                    .accounts
                    .iter()
                    .find(|a| &a.id == account)
                    .map(|a| a.def.clone())
                else {
                    return Task::none();
                };
                if let Some(u) = self.settings_ui.as_mut() {
                    u.deleting.push(cal.id.clone());
                    u.cal_error = None;
                }
                let (account, calendar, href) = (account.clone(), cal.id.clone(), href.clone());
                Task::perform(sync::delete_calendar(def, href.clone()), move |result| {
                    Message::CalendarDeleted(Box::new(Deleted {
                        account: account.clone(),
                        calendar: calendar.clone(),
                        href: href.clone(),
                        result,
                    }))
                })
            }
            _ => {
                self.store.remove_calendar(&cal.id);
                self.say(format!("{} deleted", cal.name));
                self.refresh();
                Task::none()
            }
        }
    }

    /// The server deleted a calendar, or could not.
    pub(crate) fn calendar_deleted(&mut self, d: Deleted) -> Task<Message> {
        if let Some(u) = self.settings_ui.as_mut() {
            u.deleting.retain(|c| *c != d.calendar);
        }
        let name = self
            .store
            .calendar(&d.calendar)
            .map(|c| c.name.clone())
            .unwrap_or_default();
        match d.result {
            Ok(()) => {
                if let Some(a) = self.accounts.iter_mut().find(|a| a.id == d.account) {
                    a.deleted.push(d.href);
                }
                self.store.remove_calendar(&d.calendar);
                self.say(format!("{name} deleted"));
                self.refresh();
            }
            Err(e) => match self.settings_ui.as_mut() {
                Some(u) => u.cal_error = Some((d.calendar, e)),
                None => self.say(format!("{name} could not be deleted: {e}")),
            },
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

    /// Check the form and save the account: after asking its server whether the
    /// address and login work, if `check` and they changed.
    fn save_account(&mut self, check: bool) -> Task<Message> {
        let demo = self.demo;
        let Some(f) = self.settings_ui.as_mut().and_then(|u| u.form.as_mut()) else {
            return Task::none();
        };
        if f.checking {
            return Task::none();
        }
        let def = match form_def(f) {
            Ok(d) => d,
            Err(p) => {
                f.error = Some(p.into());
                return Task::none();
            }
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
            return Task::none();
        }
        let same_login = editing
            .as_ref()
            .and_then(|id| self.accounts.iter().find(|a| &a.id == id))
            .is_some_and(|a| {
                a.def.url.trim() == def.url
                    && a.def.username == def.username
                    && a.def.password == def.password
            });
        if check && !demo && !same_login {
            if let Some(f) = self.settings_ui.as_mut().and_then(|u| u.form.as_mut()) {
                f.checking = true;
                f.error = None;
                f.failed = false;
            }
            return Task::perform(sync::check(def.clone()), move |r| {
                Message::Settings(SetMsg::Checked(def.clone(), r))
            });
        }
        self.put_account(editing, def, None);
        Task::none()
    }

    /// The server's answer to the check. One for a form changed since is dropped.
    fn account_checked(&mut self, def: AccountDef, result: Result<usize, String>) -> Task<Message> {
        let Some(f) = self.settings_ui.as_mut().and_then(|u| u.form.as_mut()) else {
            return Task::none();
        };
        f.checking = false;
        if form_def(f).ok().as_ref() != Some(&def) {
            return Task::none();
        }
        match result {
            Ok(found) => {
                let editing = f.editing.clone();
                self.put_account(editing, def, Some(found));
            }
            Err(e) => {
                f.error = Some(e);
                f.failed = true;
            }
        }
        Task::none()
    }

    fn put_account(&mut self, editing: Option<String>, def: AccountDef, found: Option<usize>) {
        let id = def.id();
        let name = def.name.clone();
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
                match (editing, found) {
                    (None, Some(0)) => self.say(format!("{name} added; it has no calendars yet")),
                    (None, Some(1)) => self.say(format!("{name} added, with 1 calendar")),
                    (None, Some(n)) => self.say(format!("{name} added, with {n} calendars")),
                    _ => {}
                }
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
                let unsent = match self.store.unsent_for(&a.id) {
                    0 => String::new(),
                    1 => " One change made here has not reached the server yet and will be lost."
                        .into(),
                    n => format!(
                        " {n} changes made here have not reached the server yet and will be lost."
                    ),
                };
                block = block.push(
                    container(
                        column![
                            styled(format!("Remove {}? Its calendars leave this computer; nothing changes on the server.{unsent}", a.def.name), ts::BODY),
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
                g = g.push(self.calendar_line(p, ui, cal));
            }
            col = col.push(g);
        }
        col = col.push(match &ui.new_cal {
            Some(f) => self.calendar_form(p, f),
            None => row![widgets::text_button(
                p,
                Btn::Quiet,
                Some("plus"),
                "New calendar",
                None,
                Some(SetMsg::NewCalendar)
            )]
            .into(),
        });
        col.into()
    }

    /// One calendar: colour, name, and what can be done with it, with whatever is
    /// open below (the colour picker, a question, an error).
    fn calendar_line<'a>(
        &'a self,
        p: &'static Palette,
        ui: &'a SettingsUi,
        cal: &'a Calendar,
    ) -> Element<'a, SetMsg> {
        let muted = c(p.text_muted);
        let open = ui.color_open.as_deref() == Some(cal.id.as_str());
        let deleting = ui.deleting.contains(&cal.id);
        let dot = button(container(style::swatch(p, cal.color, 14.0)).center(28))
            .padding(0)
            .on_press(SetMsg::ColorOpen(cal.id.clone()))
            .style(style::button_style(p, Btn::Icon { active: open }));
        let renaming = ui
            .renaming
            .as_ref()
            .filter(|(id, _)| *id == cal.id)
            .map(|(_, name)| name);
        let mut line = row![widgets::tip(p, dot, "Colour")]
            .spacing(8)
            .align_y(Alignment::Center);
        if let Some(name) = renaming {
            line = line
                .push(
                    text_input("Name", name)
                        .id(Id::new(RENAME_ID))
                        .on_input(SetMsg::RenameText)
                        .on_submit(SetMsg::RenameSave)
                        .size(14)
                        .padding([4, 8])
                        .width(Length::Fill)
                        .style(style::text_input_style(p, false)),
                )
                .push(widgets::icon_button_sm(
                    p,
                    "check",
                    "Save",
                    (!name.trim().is_empty()).then_some(SetMsg::RenameSave),
                    false,
                ))
                .push(widgets::icon_button_sm(
                    p,
                    "x",
                    "Cancel",
                    Some(SetMsg::RenameCancel),
                    false,
                ));
        } else {
            let mut name = row![styled(cal.name.clone(), ts::BODY)]
                .spacing(8)
                .align_y(Alignment::Center);
            let note = if deleting {
                Some("deleting…")
            } else if cal.read_only {
                Some("read-only")
            } else if !cal.events {
                Some("tasks")
            } else if !cal.todos {
                Some("events")
            } else {
                None
            };
            if let Some(n) = note {
                name = name.push(styled(n, ts::CAPTION).color(muted));
            }
            // A read-only calendar belongs to someone else: no renaming or deleting it.
            let can_change = !cal.read_only && !deleting;
            line = line
                .push(container(name).width(Length::Fill))
                .push(widgets::icon_button_sm(
                    p,
                    "pencil",
                    "Rename",
                    can_change.then(|| SetMsg::Rename(cal.id.clone())),
                    false,
                ))
                .push(widgets::icon_button_sm(
                    p,
                    if cal.visible { "eye" } else { "eye-off" },
                    if cal.visible { "Hide" } else { "Show" },
                    Some(SetMsg::Visible(cal.id.clone())),
                    false,
                ))
                .push(widgets::icon_button_sm(
                    p,
                    "trash",
                    "Delete",
                    can_change.then(|| SetMsg::AskDelete(Some(cal.id.clone()))),
                    false,
                ));
        }
        let mut block = Column::new().push(line);
        if open {
            block = block.push(color_picker(p, &cal.id, cal.color, &ui.hex));
        }
        if ui.confirm_delete.as_deref() == Some(cal.id.as_str()) {
            block = block.push(self.delete_question(p, cal));
        }
        if let Some((_, e)) = ui.cal_error.as_ref().filter(|(id, _)| *id == cal.id) {
            block = block.push(
                container(
                    row![
                        icon("info", 14.0, c(p.cal_red_mark)),
                        styled(format!("Not deleted: {e}"), weighted(ts::CAPTION, 600))
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .padding(Padding {
                    top: 2.0,
                    bottom: 6.0,
                    left: 36.0,
                    right: 0.0,
                }),
            );
        }
        block.into()
    }

    fn delete_question<'a>(&self, p: &'static Palette, cal: &Calendar) -> Element<'a, SetMsg> {
        let (items, unsent) = self.store.count_in(&cal.id);
        let what = match items {
            0 => "It is empty.".to_string(),
            1 => "Its one event or task goes with it.".to_string(),
            n => format!("Its {n} events and tasks go with it."),
        };
        let account = cal
            .account
            .as_ref()
            .and_then(|id| self.accounts.iter().find(|a| &a.id == id));
        let mut text = match account {
            Some(a) => format!(
                "Delete {} from {}? {what} It is deleted on the server too, for every app that syncs it.",
                cal.name, a.def.name
            ),
            None => format!("Delete {}? {what} This cannot be undone.", cal.name),
        };
        match unsent {
            0 => {}
            1 => text += " One change has not been sent yet.",
            n => text += &format!(" {n} changes have not been sent yet."),
        }
        container(
            column![
                styled(text, ts::BODY),
                row![
                    space::horizontal(),
                    widgets::text_button(
                        p,
                        Btn::Quiet,
                        None,
                        "Cancel",
                        None,
                        Some(SetMsg::AskDelete(None))
                    ),
                    widgets::text_button(
                        p,
                        Btn::Danger,
                        None,
                        "Delete",
                        None,
                        Some(SetMsg::Delete(cal.id.clone()))
                    ),
                ]
                .spacing(8),
            ]
            .spacing(12),
        )
        .padding(12)
        .width(Length::Fill)
        .style(note_box(p))
        .into()
    }

    fn calendar_form<'a>(
        &'a self,
        p: &'static Palette,
        f: &'a CalendarForm,
    ) -> Element<'a, SetMsg> {
        let label = |s: &'static str| styled(s, ts::LABEL).color(c(p.text_muted));
        let mut col = column![
            styled("New calendar", ts::BODY_STRONG),
            column![
                label("Name"),
                text_input("Shown in the sidebar", &f.name)
                    .id(Id::new(NEW_CAL_ID))
                    .on_input(SetMsg::CalName)
                    .on_submit(SetMsg::CreateCalendar)
                    .size(14)
                    .padding([6, 10])
                    .style(style::text_input_style(p, false)),
            ]
            .spacing(4),
        ]
        .spacing(12);
        let places = self.places();
        if places.len() > 1 {
            col = col.push(
                column![
                    label("Where"),
                    pick_list(places, Some(f.place.clone()), SetMsg::CalPlace)
                        .font(style::sans(400))
                        .text_size(14)
                        .padding([6, 10])
                        .width(240)
                        .style(style::pick_list_style(p, false))
                        .menu_style(style::menu_style(p)),
                ]
                .spacing(4),
            );
        }
        let holds = widgets::segmented(
            p,
            &[
                ("Events and tasks", SetMsg::CalHolds(Holds::Both), 136.0),
                ("Events", SetMsg::CalHolds(Holds::Events), 80.0),
                ("Tasks", SetMsg::CalHolds(Holds::Tasks), 72.0),
            ],
            Some(match f.holds {
                Holds::Both => 0,
                Holds::Events => 1,
                Holds::Tasks => 2,
            }),
        );
        col = col
            .push(column![label("Holds"), holds].spacing(4))
            .push(column![label("Colour"), color_dots(p, f.color, SetMsg::CalColor)].spacing(4));
        if f.place.account.is_some() {
            col = col.push(
                styled(
                    "It is made on the server now, so the account's other apps get it too.",
                    ts::CAPTION,
                )
                .color(c(p.text_muted)),
            );
        }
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
                    Some(SetMsg::CancelCalendar)
                ),
                widgets::text_button(
                    p,
                    Btn::Primary,
                    None,
                    if f.busy { "Adding…" } else { "Add" },
                    None,
                    (!f.busy).then_some(SetMsg::CreateCalendar)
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
}

fn form(ui: &mut SettingsUi, f: impl FnOnce(&mut AccountForm)) {
    if let Some(form) = ui.form.as_mut() {
        f(form);
        form.error = None;
        form.failed = false;
    }
}

fn cal_form(ui: &mut SettingsUi, f: impl FnOnce(&mut CalendarForm)) {
    if let Some(form) = ui.new_cal.as_mut().filter(|f| !f.busy) {
        f(form);
        form.error = None;
    }
}

/// The account the form describes, or what is missing.
fn form_def(f: &AccountForm) -> Result<AccountDef, &'static str> {
    let url = f.url.trim().to_string();
    let parsed = url::Url::parse(&url);
    if url.is_empty() {
        return Err("Enter the server address.");
    }
    if !parsed
        .as_ref()
        .is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host().is_some())
    {
        return Err("The server address should start with https://.");
    }
    if f.username.trim().is_empty() {
        return Err("Enter the username.");
    }
    Ok(AccountDef {
        name: if f.name.trim().is_empty() {
            host_of(&url)
        } else {
            f.name.trim().to_string()
        },
        url,
        username: f.username.trim().to_string(),
        password: f.password.clone(),
    })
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
    let mut buttons = row![space::horizontal()].spacing(8);
    if f.failed {
        buttons = buttons.push(widgets::text_button(
            p,
            Btn::Quiet,
            None,
            "Save anyway",
            None,
            Some(SetMsg::SaveAnyway),
        ));
    }
    buttons = buttons
        .push(widgets::text_button(
            p,
            Btn::Quiet,
            None,
            "Cancel",
            None,
            Some(SetMsg::CancelForm),
        ))
        .push(widgets::text_button(
            p,
            Btn::Primary,
            None,
            if f.checking {
                "Checking…"
            } else if f.editing.is_some() {
                "Save"
            } else {
                "Add"
            },
            None,
            (!f.checking).then_some(SetMsg::SaveAccount),
        ));
    col = col.push(buttons);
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
    let cal = cal.to_string();
    let dots = color_dots(p, current, move |t| SetMsg::Color(cal.clone(), t));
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

/// The colours to pick from, as a row of dots.
fn color_dots<'a>(
    p: &'static Palette,
    current: Tint,
    on: impl Fn(Tint) -> SetMsg,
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
            .on_press(on(t))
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
    dots.into()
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
