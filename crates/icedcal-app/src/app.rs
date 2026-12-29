//! The window's state and how it changes.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use chrono::{NaiveDate, NaiveDateTime, Utc};
use chrono_tz::Tz;
use iced::keyboard::{self, Key, key::Named};
use iced::widget::operation;
use iced::{Event, Rectangle, Size, Subscription, Task, event, time, window};
use icedcal_core::{CalendarObject, EditScope};

use crate::config::{AccountDef, Config, ConfigFile};
use crate::dates::{
    add_days, add_months, at_minutes, first_of_month, fmt_when, minutes_of, start_of_day,
    start_of_week,
};
use crate::editor::{self, Editor, EditorMsg, Outcome, ReminderSetup, RuleState, TaskSetup};
use crate::notify::Reminders;
use crate::rules::Rule;
use crate::settings::{Settings, View};
use crate::settings_ui::{SetMsg, SettingsUi};
use crate::store::{
    Change, Entry, Instance, InstanceId, Store, WHOLE, local_of, new_object, new_task,
};
use crate::theme::{Palette, size};
use crate::timegrid::{self, Ghost, GridMsg, TimeGrid};

pub const MAX_DAYS: usize = 28;
pub const HOUR_MAX: f32 = size::HOUR_H_MAX;
pub const SEARCH_ID: &str = "search";
const UNDO_STEPS: usize = 50;
const TOAST_FOR: Duration = Duration::from_secs(6);
const SYNC_EVERY: Duration = Duration::from_secs(5 * 60);
/// How often due reminders are looked for.
const REMIND_EVERY: Duration = Duration::from_secs(5);

pub struct Toast {
    pub message: String,
    pub since: Instant,
    /// It reports a change that Undo takes back.
    pub undo: bool,
}

/// A change to a repeating event, waiting for "which part of the series?".
pub struct ScopeAsk {
    pub action: ScopeAction,
    pub instance: Instance,
    pub allow_this: bool,
    pub choice: EditScope,
}

pub enum ScopeAction {
    Edit { change: Change, calendar: String },
    Move(Change),
    Delete,
}

pub struct SearchHit {
    pub instance: Instance,
    pub when: String,
}

/// An account from `config.toml`, and how its syncing goes.
pub struct AccountState {
    pub def: AccountDef,
    pub id: String,
    pub syncing: bool,
    /// Asked to sync again while a sync was running.
    pub again: bool,
    pub last_sync: Option<NaiveDateTime>,
    pub error: Option<String>,
    /// A sync is on its way for changes made here.
    pub scheduled: bool,
    /// Calendars deleted on the server from here, until a listing no longer has them:
    /// a sync that listed them before they went must not bring them back.
    pub deleted: Vec<String>,
}

pub struct App {
    pub store: Store,
    pub tz: Tz,
    pub(crate) data_dir: Option<PathBuf>,
    saved: Settings,
    pub config: Config,
    pub(crate) config_file: ConfigFile,
    /// The theme's key: a built-in one or one from `config.toml`.
    pub theme: String,
    palette: &'static Palette,
    pub accounts: Vec<AccountState>,
    pub settings_ui: Option<SettingsUi>,
    reminders: Reminders,
    /// Accounts to sync at the end of this update.
    pub(crate) pending_now: Vec<String>,
    /// The demo: nothing is saved and accounts stay offline.
    pub demo: bool,
    pub h24: bool,
    pub week_start: usize,
    pub now: NaiveDateTime,

    pub view: View,
    pub n: usize,
    pub start: NaiveDate,
    pub month: NaiveDate,
    pub mini: NaiveDate,
    pub hour_h: f32,
    pub scroll: f32,
    pub sidebar: bool,
    pub window: Size,

    /// The days the time grid shows, kept here so the canvas can borrow them.
    pub visible_days: Vec<NaiveDate>,
    pub instances: Vec<Instance>,
    pub lanes: usize,
    pub selected: Option<(InstanceId, Option<Rectangle>)>,
    pub editor: Option<Editor>,
    pub scope: Option<ScopeAsk>,
    pub shortcuts: bool,
    pub toast: Option<Toast>,
    pub search: String,
    pub results: Vec<SearchHit>,
    /// The task list is open beside the grid.
    pub tasks_open: bool,
    /// What the task list shows: each task's current occurrence, and what was done.
    pub tasks: Vec<Instance>,
    /// The task list's "Add a task" field.
    pub task_draft: String,
    pub show_done: bool,
    history: Vec<Vec<(String, Option<Entry>)>>,
    /// Bumped on every change so the grids redraw their cached layer.
    pub rev: u64,
}

#[derive(Debug, Clone)]
pub enum Message {
    Tick,
    Resized(Size),
    Key {
        key: Key,
        modifiers: keyboard::Modifiers,
        captured: bool,
    },
    ToggleSidebar,
    Today,
    Step(i32),
    PickView(ViewPick),
    Days(i32),
    Hours(bool),
    Search(String),
    SearchPick(usize),
    Shortcuts(bool),
    NewEvent,
    ToggleTasks,
    NewTask,
    TaskDraft(String),
    AddTask,
    TaskDone(InstanceId, bool),
    OpenTask(InstanceId),
    ShowDone(bool),
    Grid(GridMsg),
    MiniMonth(i32),
    MiniPick(NaiveDate),
    ToggleCalendar(String),
    Theme(String),
    OpenSettings,
    Settings(SetMsg),
    /// Settings, Calendars, with the form for a new calendar open.
    NewCalendar,
    CalendarMade(Box<crate::settings_ui::Made>),
    CalendarDeleted(Box<crate::settings_ui::Deleted>),
    ConfigCheck,
    SyncAll,
    SyncDue(String),
    Remind,
    Notified(String, Result<(), String>),
    Synced(Box<crate::sync::Report>),
    EditSelected,
    DeleteSelected,
    DuplicateSelected,
    CloseSelection,
    Editor(EditorMsg),
    ScopeChoice(EditScope),
    ScopeApply,
    ScopeCancel,
    Undo,
    DismissToast,
    SnapshotSteps,
    SnapshotTaken(window::Screenshot),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewPick {
    Day,
    Week,
    Month,
}

/// Hour heights are multiples of 4 so every grid line lands on a whole pixel; the
/// floor (24 hours exactly filling the view) is the one exception.
pub fn snap_hour(v: f32, min: f32) -> f32 {
    if v <= min {
        min
    } else {
        ((v / 4.0).round() * 4.0).clamp((min / 4.0).ceil() * 4.0, HOUR_MAX)
    }
}

/// How far Previous and Next travel: the run itself up to a week, whole weeks beyond.
fn step_days(n: usize) -> i64 {
    if n < 7 { n as i64 } else { 7 * (n as i64 / 7) }
}

impl App {
    pub fn new(
        store: Store,
        data_dir: Option<PathBuf>,
        settings: Settings,
        tz: Tz,
        mut config_file: ConfigFile,
    ) -> (Self, Task<Message>) {
        let demo = data_dir.is_none();
        let legacy = data_dir
            .as_deref()
            .map(crate::settings::Legacy::load)
            .unwrap_or_default();
        let (config, problem) = match config_file.load(|doc| {
            if let Some(t) = &legacy.theme {
                crate::config::set_theme(doc, t);
            }
            if let Some(w) = legacy.week_start {
                crate::config::set_week_start(doc, w);
            }
            if let Some(h) = legacy.h24 {
                crate::config::set_clock(doc, h);
            }
        }) {
            Ok(c) => {
                let first = c.problems.first().map(|p| format!("config.toml: {p}"));
                (c, first)
            }
            Err(e) => (Config::default(), Some(format!("config.toml: {e}"))),
        };
        let now = Utc::now().with_timezone(&tz).naive_local();
        let n = (settings.days as usize).clamp(1, MAX_DAYS);
        let today = now.date();
        let reminders = Reminders::open(data_dir.as_deref(), Utc::now());
        let mut app = App {
            store,
            tz,
            data_dir,
            saved: settings.clone(),
            theme: config.theme.clone(),
            palette: config.palette(&config.theme),
            h24: config.h24,
            week_start: config.week_start,
            config,
            config_file,
            accounts: Vec::new(),
            settings_ui: None,
            reminders,
            pending_now: Vec::new(),
            demo,
            now,
            view: settings.view,
            n,
            start: today,
            month: first_of_month(today),
            mini: first_of_month(today),
            hour_h: snap_hour(settings.hour_height, size::HOUR_H_MIN),
            scroll: 0.0,
            sidebar: settings.sidebar,
            window: Size::new(1440.0, 900.0),
            visible_days: Vec::new(),
            instances: Vec::new(),
            lanes: 1,
            selected: None,
            editor: None,
            scope: None,
            shortcuts: false,
            toast: None,
            search: String::new(),
            results: Vec::new(),
            tasks_open: settings.tasks,
            tasks: Vec::new(),
            task_draft: String::new(),
            show_done: false,
            history: Vec::new(),
            rev: 0,
        };
        app.toast = problem.map(|message| Toast {
            message,
            since: Instant::now(),
            undo: false,
        });
        app.reconcile_accounts(true);
        app.start = app.align_start(today, n);
        app.refresh();
        // On first show, 07:00 sits 12px below the header.
        app.scroll = 7.0 * app.hour_h - 12.0;
        app.clamp_scroll();
        let first_sync = Task::done(Message::SyncAll);
        (app, Task::batch([crate::snapshot::start(), first_sync]))
    }

    pub fn palette(&self) -> &'static Palette {
        self.palette
    }

    /// Take in a newly read `config.toml`.
    pub(crate) fn apply_config(&mut self, config: Config) {
        self.theme = config.theme.clone();
        self.palette = config.palette(&config.theme);
        let week_changed = config.week_start != self.week_start;
        self.h24 = config.h24;
        self.week_start = config.week_start;
        if let Some(e) = self.editor.as_mut() {
            e.h24 = self.h24;
        }
        self.config = config;
        if week_changed {
            self.start = self.align_start(self.start, self.n);
        }
        self.reconcile_accounts(false);
        self.refresh();
    }

    /// Change `config.toml` and take in the result.
    pub(crate) fn edit_config(
        &mut self,
        f: impl FnOnce(&mut toml_edit::DocumentMut),
    ) -> Result<(), String> {
        self.config_file.edit(f)?;
        let config = self.config_file.load(|_| {})?;
        self.apply_config(config);
        Ok(())
    }

    /// Show the reminders that came due: as notifications, or in the window in the
    /// demo (and when a notification cannot be shown).
    fn remind(&mut self) -> Task<Message> {
        let due = self.reminders.check(&self.store, self.tz, Utc::now());
        if due.is_empty() || !self.config.reminders.notify {
            return Task::none();
        }
        let mut tasks = Vec::new();
        for d in due {
            let (title, body) = (d.title(), d.body(self.h24));
            let line = format!("{title} · {}", body.lines().next().unwrap_or_default());
            if self.demo {
                self.say(line);
            } else {
                tasks.push(Task::perform(crate::notify::show(title, body), move |r| {
                    Message::Notified(line.clone(), r)
                }));
            }
        }
        Task::batch(tasks)
    }

    pub(crate) fn say(&mut self, message: impl Into<String>) {
        self.toast = Some(Toast {
            message: message.into(),
            since: Instant::now(),
            undo: false,
        });
    }

    pub fn days(&self) -> Vec<NaiveDate> {
        (0..self.n)
            .map(|i| add_days(self.start, i as i64))
            .collect()
    }

    fn align_start(&self, date: NaiveDate, n: usize) -> NaiveDate {
        if n >= 7 {
            start_of_week(date, self.week_start)
        } else {
            date
        }
    }

    fn today_in_view(&self) -> bool {
        let t = self.now.date();
        t >= self.start && t < add_days(self.start, self.n as i64)
    }

    /// The days the current view covers, `[from, to)`.
    fn range(&self) -> (NaiveDate, NaiveDate) {
        match self.view {
            View::Month => {
                let g = start_of_week(self.month, self.week_start);
                (g, add_days(g, 42))
            }
            View::Grid => (self.start, add_days(self.start, self.n as i64)),
        }
    }

    /// Re-expand what is on screen.
    pub(crate) fn refresh(&mut self) {
        let (from, to) = self.range();
        self.instances = self.store.instances(from, to, self.tz);
        self.tasks = self.store.tasks(Utc::now(), self.tz);
        self.visible_days = self.days();
        let days = &self.visible_days;
        self.lanes = TimeGrid::new(
            days,
            &self.instances,
            &self.tasks,
            self.hour_h,
            0.0,
            self.now,
            self.h24,
            self.week_start,
            None,
            None,
            self.palette(),
            0,
        )
        .lanes();
        if let Some((id, _)) = &self.selected
            && !self.instances.iter().any(|i| i.id == *id)
        {
            self.selected = None;
        }
        let floor = self.hour_floor();
        if self.hour_h < floor {
            self.hour_h = floor;
        }
        self.clamp_scroll();
        self.update_search();
    }

    /// The canvas the grids draw into.
    pub fn grid_size(&self) -> Size {
        let w = self.window.width
            - if self.sidebar { size::SIDEBAR_W } else { 0.0 }
            - if self.tasks_open { size::TASKS_W } else { 0.0 };
        Size::new(
            w.max(100.0),
            (self.window.height - size::TOOLBAR_H).max(100.0),
        )
    }

    pub fn grid_origin(&self) -> iced::Point {
        iced::Point::new(
            if self.sidebar { size::SIDEBAR_W } else { 0.0 },
            size::TOOLBAR_H,
        )
    }

    fn body_height(&self) -> f32 {
        self.grid_size().height - timegrid::header_height(self.lanes)
    }

    /// The smallest hour height: the one at which 24 hours exactly fill the view.
    pub fn hour_floor(&self) -> f32 {
        (self.body_height() / 24.0)
            .ceil()
            .clamp(size::HOUR_H_MIN, HOUR_MAX)
    }

    fn clamp_scroll(&mut self) {
        let max = (24.0 * self.hour_h - self.body_height()).max(0.0);
        self.scroll = self.scroll.clamp(0.0, max);
    }

    /// Change the hour height keeping one moment fixed: the one `anchor` px below the
    /// header, else the middle of the view.
    fn set_hour(&mut self, next: f32, anchor: Option<f32>) {
        let next = snap_hour(next, self.hour_floor());
        if next == self.hour_h {
            return;
        }
        self.selected = None;
        let a = anchor.unwrap_or(self.body_height() / 2.0);
        let t = (self.scroll + a) / self.hour_h;
        self.hour_h = next;
        self.scroll = t * next - a;
        self.clamp_scroll();
    }

    /// Change the day count, keeping `anchor` at the same fraction of the width.
    fn set_days(&mut self, count: i64, anchor: Option<(NaiveDate, f32)>) {
        let count = count.clamp(1, MAX_DAYS as i64) as usize;
        if count == self.n && self.view == View::Grid {
            return;
        }
        self.selected = None;
        self.view = View::Grid;
        let keep = if self.today_in_view() {
            self.now.date()
        } else {
            self.start
        };
        let back = |frac: f32| (frac * count as f32).floor() as i64;
        self.start = if count >= 7 {
            start_of_week(
                anchor.map_or(keep, |(d, f)| add_days(d, 3 - back(f))),
                self.week_start,
            )
        } else {
            anchor.map_or(keep, |(d, f)| add_days(d, -back(f)))
        };
        self.n = count;
        self.mini = first_of_month(self.start);
        self.refresh();
    }

    fn go_to(&mut self, date: NaiveDate) {
        self.start = self.align_start(date, self.n);
        self.month = first_of_month(date);
        self.mini = first_of_month(date);
    }

    fn step(&mut self, dir: i32) {
        self.selected = None;
        match self.view {
            View::Month => {
                self.month = add_months(self.month, dir);
                self.mini = self.month;
                self.start = self.align_start(self.month, self.n);
            }
            View::Grid => {
                self.start = add_days(self.start, dir as i64 * step_days(self.n));
                self.month = first_of_month(self.start);
                self.mini = self.month;
            }
        }
        self.refresh();
    }

    fn pick_view(&mut self, v: ViewPick) {
        self.selected = None;
        match v {
            ViewPick::Month => {
                self.view = View::Month;
                self.month = first_of_month(if self.today_in_view() {
                    self.now.date()
                } else {
                    self.start
                });
                self.refresh();
            }
            ViewPick::Day => self.set_days(1, None),
            ViewPick::Week => self.set_days(7, None),
        }
    }

    fn open_day(&mut self, d: NaiveDate) {
        self.selected = None;
        self.view = View::Grid;
        self.n = 1;
        self.start = d;
        self.mini = first_of_month(d);
        self.refresh();
    }

    pub fn title(&self) -> String {
        match self.view {
            View::Month => crate::dates::fmt_month(self.month),
            View::Grid => {
                crate::dates::fmt_period(self.start, add_days(self.start, self.n as i64 - 1))
            }
        }
    }

    pub fn week_label(&self) -> Option<String> {
        (self.view == View::Grid && self.n <= 7)
            .then(|| format!("W{}", crate::dates::iso_week(self.start)))
    }

    pub fn can_undo(&self) -> bool {
        !self.history.is_empty()
    }

    pub fn modal_open(&self) -> bool {
        self.editor.is_some()
            || self.scope.is_some()
            || self.shortcuts
            || self.settings_ui.is_some()
    }

    pub fn selected_instance(&self) -> Option<&Instance> {
        let (id, _) = self.selected.as_ref()?;
        self.instances.iter().find(|i| i.id == *id)
    }

    /// The editor's unsaved new event, drawn in the grid behind the dialog.
    pub fn draft_ghost(&self) -> Option<Ghost> {
        let e = self
            .editor
            .as_ref()
            .filter(|e| e.is_new() && !e.is_task())?;
        Some(Ghost {
            start: e.start,
            end: e.end,
            all_day: e.all_day,
            title: e.title.clone(),
        })
    }

    /// Where an occurrence is drawn, in window coordinates.
    pub fn rect_of(&self, id: &InstanceId) -> Option<Rectangle> {
        let o = self.grid_origin();
        let size = self.grid_size();
        if self.view != View::Grid {
            return None;
        }
        let days = self.days();
        let tg = TimeGrid::new(
            &days,
            &self.instances,
            &self.tasks,
            self.hour_h,
            self.scroll,
            self.now,
            self.h24,
            self.week_start,
            None,
            None,
            self.palette(),
            0,
        );
        let r = tg.rect_of(size, id)?;
        Some(Rectangle::new(
            iced::Point::new(r.x + o.x, r.y + o.y),
            r.size(),
        ))
    }

    // -- changes to events ------------------------------------------------------------

    fn commit(&mut self, message: &str, f: impl FnOnce(&mut Self) -> Result<(), String>) {
        self.store.begin();
        let res = f(self);
        let changes = self.store.end();
        match res {
            Ok(()) => {
                self.history.push(changes);
                if self.history.len() > UNDO_STEPS {
                    self.history.remove(0);
                }
                self.toast = Some(Toast {
                    message: message.to_string(),
                    since: Instant::now(),
                    undo: true,
                });
            }
            Err(e) => {
                self.store.revert(changes);
                self.toast = Some(Toast {
                    message: e,
                    since: Instant::now(),
                    undo: false,
                });
            }
        }
        self.refresh();
    }

    fn undo(&mut self) {
        if let Some(prev) = self.history.pop() {
            self.store.revert(prev);
            self.toast = None;
            self.selected = None;
            self.refresh();
        }
    }

    fn apply_change(
        &mut self,
        inst: &Instance,
        change: Change,
        scope: EditScope,
        calendar: Option<&str>,
    ) -> Result<(), String> {
        let tz = self.tz;
        self.writable(&inst.calendar)?;
        if let Some(c) = calendar {
            self.writable(c)?;
        }
        let entry = self
            .store
            .entry(&inst.id.entry)
            .ok_or("The event is no longer there.")?;
        let obj = entry.obj.clone();
        let moving_cal = calendar
            .filter(|c| *c != entry.calendar)
            .map(str::to_string);
        let rid = inst.rid.as_ref();
        let err = |e: icedcal_core::EditError| e.to_string();

        // A rule removed from the whole series leaves one event at this occurrence.
        if inst.recurring && scope == EditScope::AllOccurrences && matches!(change.rule, Some(None))
        {
            let mut item = obj.occurrence_item(rid).map_err(err)?;
            change.apply_to(&mut item, tz);
            strip_recurrence(&mut item);
            item.touch();
            let mut single = CalendarObject {
                items: vec![item],
                ..obj.clone()
            };
            single.sync_timezones();
            self.store.apply(
                &inst.id.entry,
                icedcal_core::EditOutcome {
                    updated: Some(single),
                    created: None,
                },
                None,
            );
            if let Some(c) = &moving_cal {
                self.store.move_to(&inst.id.entry, c);
            }
            return Ok(());
        }
        // One occurrence moved to another calendar becomes an event of its own there.
        if inst.recurring
            && scope == EditScope::ThisOccurrence
            && let Some(c) = &moving_cal
        {
            let mut item = obj.occurrence_item(rid).map_err(err)?;
            change.apply_to(&mut item, tz);
            strip_recurrence(&mut item);
            item.set_uid(&uuid::Uuid::new_v4().to_string());
            let mut copy = CalendarObject::new(item);
            copy.sync_timezones();
            let out = obj
                .delete(rid, EditScope::ThisOccurrence, tz)
                .map_err(err)?;
            self.store.apply(&inst.id.entry, out, None);
            self.store.add(c, copy);
            return Ok(());
        }
        let out = obj
            .edit(rid, scope, tz, |it| change.apply_to(it, tz))
            .map_err(err)?;
        let split = out.created.is_some();
        self.store.apply(&inst.id.entry, out, moving_cal.as_deref());
        if let (Some(c), false) = (&moving_cal, split) {
            self.store.move_to(&inst.id.entry, c);
        }
        Ok(())
    }

    fn delete(&mut self, inst: &Instance, scope: EditScope) -> Result<(), String> {
        self.writable(&inst.calendar)?;
        let entry = self
            .store
            .entry(&inst.id.entry)
            .ok_or("The event is no longer there.")?;
        let out = entry
            .obj
            .delete(inst.rid.as_ref(), scope, self.tz)
            .map_err(|e| e.to_string())?;
        self.store.apply(&inst.id.entry, out, None);
        Ok(())
    }

    /// Refuse changes to a calendar its server does not let us write.
    fn writable(&self, calendar: &str) -> Result<(), String> {
        match self.store.calendar(calendar) {
            Some(c) if c.read_only => Err(format!("“{}” is read-only.", c.name)),
            _ => Ok(()),
        }
    }

    fn duplicate(&mut self, inst: &Instance) -> Result<(), String> {
        let tz = self.tz;
        self.writable(&inst.calendar)?;
        let entry = self
            .store
            .entry(&inst.id.entry)
            .ok_or("The event is no longer there.")?;
        let calendar = entry.calendar.clone();
        let mut item = entry
            .obj
            .occurrence_item(inst.rid.as_ref())
            .map_err(|e| e.to_string())?;
        strip_recurrence(&mut item);
        if !inst.recurring {
            let shift = chrono::Duration::days(1);
            Change::times(inst.start + shift, inst.end + shift).apply_to(&mut item, tz);
        }
        item.set_uid(&uuid::Uuid::new_v4().to_string());
        let mut copy = CalendarObject::new(item);
        copy.sync_timezones();
        self.store.add(&calendar, copy);
        Ok(())
    }

    fn remove(&mut self, inst: Instance) {
        self.selected = None;
        self.editor = None;
        if inst.recurring {
            self.scope = Some(ScopeAsk {
                action: ScopeAction::Delete,
                instance: inst,
                allow_this: true,
                choice: EditScope::ThisOccurrence,
            });
        } else {
            let msg = format!("{} deleted", noun(&inst));
            self.commit(&msg, |a| a.delete(&inst, WHOLE));
        }
    }

    fn change_time(&mut self, id: &InstanceId, start: NaiveDateTime, end: NaiveDateTime) {
        self.selected = None;
        let Some(inst) = self.instances.iter().find(|i| i.id == *id).cloned() else {
            return;
        };
        let change = Change::times(start, end);
        if inst.recurring {
            self.scope = Some(ScopeAsk {
                action: ScopeAction::Move(change),
                instance: inst,
                allow_this: true,
                choice: EditScope::ThisOccurrence,
            });
        } else {
            self.commit("Event moved", |a| {
                a.apply_change(&inst, change, WHOLE, None)
            });
        }
    }

    // -- the editor -------------------------------------------------------------------

    fn open_new(
        &mut self,
        start: NaiveDateTime,
        end: NaiveDateTime,
        all_day: bool,
    ) -> Task<Message> {
        self.selected = None;
        let calendar = self
            .store
            .calendars
            .iter()
            .find(|c| c.visible && !c.read_only && c.events)
            .or(self
                .store
                .calendars
                .iter()
                .find(|c| !c.read_only && c.events))
            .map(|c| c.id.clone())
            .unwrap_or_default();
        let alarms = self
            .config
            .reminders
            .for_event(all_day)
            .map(|r| vec![r.to_alarm(None, all_day, icedcal_core::Related::Start)])
            .unwrap_or_default();
        self.editor = Some(Editor::new(
            None,
            String::new(),
            start,
            end,
            all_day,
            RuleState::None,
            calendar,
            String::new(),
            "",
            self.h24,
            self.reminder_setup(alarms),
            None,
        ));
        operation::focus(editor::TITLE_ID)
    }

    fn new_event(&mut self) -> Task<Message> {
        let base = if self.view == View::Grid && !self.today_in_view() {
            at_minutes(self.start, 9 * 60)
        } else {
            at_minutes(self.now.date(), (minutes_of(self.now) + 30) / 30 * 30)
        };
        self.open_new(base, base + chrono::Duration::hours(1), false)
    }

    fn edit(&mut self, id: &InstanceId) -> Task<Message> {
        let Some(inst) = self.instances.iter().find(|i| i.id == *id).cloned() else {
            return Task::none();
        };
        self.selected = None;
        let rule = self.rule_of(&inst.id.entry);
        self.editor = Some(Editor::new(
            Some(inst.clone()),
            inst.title.clone(),
            inst.start,
            inst.end,
            inst.all_day,
            rule,
            inst.calendar.clone(),
            inst.location.clone(),
            &inst.description,
            self.h24,
            self.reminder_setup(inst.alarms.clone()),
            None,
        ));
        operation::focus(editor::TITLE_ID)
    }

    // -- tasks ------------------------------------------------------------------------

    /// Where a new task goes: the first shown calendar that takes tasks.
    pub fn task_list(&self) -> Option<&crate::store::Calendar> {
        let ok = |c: &&crate::store::Calendar| !c.read_only && c.todos;
        let cals = &self.store.calendars;
        cals.iter()
            .filter(ok)
            .find(|c| c.visible)
            .or(cals.iter().find(ok))
    }

    /// The editor for a new task, titled with what the list's field holds.
    fn new_task(&mut self) -> Task<Message> {
        let Some(calendar) = self.task_list().map(|c| c.id.clone()) else {
            self.say("No calendar takes tasks.");
            return Task::none();
        };
        self.selected = None;
        let title = std::mem::take(&mut self.task_draft).trim().to_string();
        let day = start_of_day(self.now.date());
        self.editor = Some(Editor::new(
            None,
            title,
            day,
            day,
            true,
            RuleState::None,
            calendar,
            String::new(),
            "",
            self.h24,
            self.reminder_setup(Vec::new()),
            Some(TaskSetup {
                dated: false,
                priority: None,
            }),
        ));
        operation::focus(editor::TITLE_ID)
    }

    /// Add what the list's field holds as a task without a due date.
    fn add_task(&mut self) {
        let title = self.task_draft.trim().to_string();
        let Some(calendar) = self.task_list().map(|c| c.id.clone()) else {
            return;
        };
        if title.is_empty() {
            return;
        }
        self.task_draft.clear();
        let obj = new_task(&title, None, true, "", None, None, self.tz);
        self.commit("Task added", |a| {
            a.store.add(&calendar, obj);
            Ok(())
        });
    }

    fn open_task(&mut self, id: &InstanceId) -> Task<Message> {
        let Some(inst) = self.tasks.iter().find(|i| i.id == *id).cloned() else {
            return Task::none();
        };
        let Some(task) = inst.task.clone() else {
            return Task::none();
        };
        self.selected = None;
        let rule = self.rule_of(&inst.id.entry);
        let at = task.due.unwrap_or_else(|| start_of_day(self.now.date()));
        self.editor = Some(Editor::new(
            Some(inst.clone()),
            inst.title.clone(),
            at,
            at,
            inst.all_day,
            rule,
            inst.calendar.clone(),
            inst.location.clone(),
            &inst.description,
            self.h24,
            self.reminder_setup(inst.alarms.clone()),
            Some(TaskSetup {
                dated: task.due.is_some(),
                priority: task.priority,
            }),
        ));
        operation::focus(editor::TITLE_ID)
    }

    /// Tick a task off, or open it again: for a repeating one, just this occurrence.
    fn set_done(&mut self, id: &InstanceId, done: bool) {
        let Some(inst) = self.tasks.iter().find(|i| i.id == *id).cloned() else {
            return;
        };
        let tz = self.tz;
        self.commit(
            if done {
                "Task completed"
            } else {
                "Task opened again"
            },
            |a| {
                a.writable(&inst.calendar)?;
                let entry = a
                    .store
                    .entry(&inst.id.entry)
                    .ok_or("The task is no longer there.")?;
                let out = entry
                    .obj
                    .set_todo_done(inst.rid.as_ref(), done, tz)
                    .map_err(|e| e.to_string())?;
                a.store.apply(&inst.id.entry, out, None);
                Ok(())
            },
        );
    }

    /// The series' rule as the editor takes it.
    fn rule_of(&self, entry: &str) -> RuleState {
        self.store
            .entry(entry)
            .and_then(|e| e.obj.master())
            .and_then(|m| {
                let rr = m.rrule()?;
                let start = m.anchor().map(|s| local_of(&s, self.tz).date())?;
                Some(match Rule::from_rrule(&rr, start, self.tz) {
                    Some(r) => RuleState::Rule(r),
                    None => RuleState::Kept(rr.to_string()),
                })
            })
            .unwrap_or(RuleState::None)
    }

    fn reminder_setup(&self, alarms: Vec<icedcal_core::Alarm>) -> ReminderSetup {
        ReminderSetup {
            alarms,
            defaults: self.config.reminders.clone(),
            tz: self.tz,
        }
    }

    fn save_editor(&mut self) {
        let Some(e) = self.editor.take() else {
            return;
        };
        let description = e.description_text();
        if e.is_task() {
            self.save_task(e, description);
            return;
        }
        let Some(target) = e.target.clone() else {
            let (tz, rule) = (self.tz, e.rule.rule().cloned());
            let mut obj = new_object(
                &e.title,
                e.start,
                e.end,
                e.all_day,
                &e.location,
                &description,
                rule.as_ref(),
                tz,
            );
            if let Some(item) = obj.items.first_mut() {
                item.set_alarms(e.alarms());
            }
            self.commit("Event added", |a| {
                a.store.add(&e.calendar, obj);
                Ok(())
            });
            return;
        };
        let rule_changed = e.rule_changed();
        let change = Change {
            title: Some(e.title.clone()),
            start: Some(e.start),
            end: Some(e.end),
            all_day: Some(e.all_day),
            location: Some(e.location.clone()),
            description: Some(description),
            rule: match (&e.rule, rule_changed) {
                (_, false) | (RuleState::Kept(_), _) => None,
                (RuleState::None, true) => Some(None),
                (RuleState::Rule(r), true) => Some(Some(r.clone())),
            },
            alarms: e.changed_alarms(),
            due: None,
            priority: None,
        };
        if target.recurring {
            self.scope = Some(ScopeAsk {
                action: ScopeAction::Edit {
                    change,
                    calendar: e.calendar.clone(),
                },
                instance: target,
                allow_this: !rule_changed,
                choice: if rule_changed {
                    EditScope::ThisAndFollowing
                } else {
                    EditScope::ThisOccurrence
                },
            });
        } else {
            let calendar = e.calendar.clone();
            self.commit("Event saved", |a| {
                a.apply_change(&target, change, WHOLE, Some(&calendar))
            });
        }
    }

    fn save_task(&mut self, e: Editor, description: String) {
        let rule = match (&e.rule, e.rule_changed()) {
            (_, false) | (RuleState::Kept(_), _) => None,
            (RuleState::None, true) => Some(None),
            (RuleState::Rule(r), true) => Some(Some(r.clone())),
        };
        let Some(target) = e.target.clone() else {
            let mut obj = new_task(
                &e.title,
                e.due(),
                e.all_day,
                &description,
                e.rule.rule(),
                e.priority,
                self.tz,
            );
            if let Some(item) = obj.items.first_mut() {
                item.set_alarms(e.alarms());
            }
            self.commit("Task added", |a| {
                a.store.add(&e.calendar, obj);
                Ok(())
            });
            return;
        };
        let rule_changed = rule.is_some();
        let change = Change {
            title: Some(e.title.clone()),
            all_day: Some(e.all_day),
            description: Some(description),
            rule,
            alarms: e.changed_alarms(),
            priority: Some(e.priority),
            ..Change::due(e.due(), e.all_day)
        };
        let calendar = e.calendar.clone();
        if target.recurring && target.rid.is_some() {
            self.scope = Some(ScopeAsk {
                action: ScopeAction::Edit { change, calendar },
                instance: target,
                allow_this: !rule_changed,
                choice: if rule_changed {
                    EditScope::ThisAndFollowing
                } else {
                    EditScope::ThisOccurrence
                },
            });
        } else {
            self.commit("Task saved", |a| {
                a.apply_change(&target, change, WHOLE, Some(&calendar))
            });
        }
    }

    fn choose_scope(&mut self) {
        let Some(ask) = self.scope.take() else {
            return;
        };
        let scope = ask.choice;
        let inst = ask.instance;
        let what = noun(&inst);
        match ask.action {
            ScopeAction::Delete => {
                self.commit(&format!("{what} deleted"), |a| a.delete(&inst, scope))
            }
            ScopeAction::Move(change) => self.commit(&format!("{what} moved"), |a| {
                a.apply_change(&inst, change, scope, None)
            }),
            ScopeAction::Edit { change, calendar } => self.commit(&format!("{what} saved"), |a| {
                a.apply_change(&inst, change, scope, Some(&calendar))
            }),
        }
    }

    // -- search -----------------------------------------------------------------------

    fn update_search(&mut self) {
        let q = self.search.trim().to_lowercase();
        self.results.clear();
        if q.is_empty() {
            return;
        }
        let today = self.now.date();
        let mut hits = Vec::new();
        for e in &self.store.entries {
            let matches = e.obj.items.iter().any(|it| {
                [it.summary(), it.location(), it.description()]
                    .into_iter()
                    .flatten()
                    .any(|s| s.to_lowercase().contains(&q))
            });
            if !matches {
                continue;
            }
            let Some(cal) = self.store.calendar(&e.calendar) else {
                continue;
            };
            let one = Store::in_memory(
                vec![crate::store::Calendar {
                    visible: true,
                    ..cal.clone()
                }],
                vec![e.clone()],
            );
            let next = one
                .instances(today, add_days(today, 400), self.tz)
                .into_iter()
                .find(|i| i.end > start_of_day(today) || i.start >= start_of_day(today))
                .or_else(|| one.instances(add_days(today, -400), today, self.tz).pop());
            if let Some(i) = next {
                hits.push(i);
            }
            // A task: its current occurrence, else what was done last.
            if let Some(t) = self
                .tasks
                .iter()
                .filter(|t| t.id.entry == e.id)
                .min_by_key(|t| {
                    t.task
                        .as_ref()
                        .map(|k| (k.is_done(), std::cmp::Reverse(k.completed)))
                })
            {
                hits.push(t.clone());
            }
        }
        hits.sort_by_key(|i| (i.task.is_some(), i.start));
        self.results = hits
            .into_iter()
            .take(8)
            .map(|i| SearchHit {
                when: match &i.task {
                    Some(k) if k.is_done() => "Done".into(),
                    Some(k) => k.due.map_or("Task".into(), |d| {
                        format!("Due {}", crate::dates::fmt_due(d, i.all_day, self.h24))
                    }),
                    None => fmt_when(i.start, i.end, i.all_day, self.h24),
                },
                instance: i,
            })
            .collect();
    }

    fn pick_result(&mut self, idx: usize) -> Task<Message> {
        let Some(hit) = self.results.get(idx) else {
            return Task::none();
        };
        let inst = hit.instance.clone();
        self.search.clear();
        self.results.clear();
        if inst.task.is_some() {
            if !self.tasks_open {
                self.tasks_open = true;
                self.refresh();
            }
            return self.open_task(&inst.id);
        }
        let day = inst.start.date();
        if self.view == View::Month {
            self.month = first_of_month(day);
        }
        self.go_to(day);
        self.refresh();
        if self.view == View::Grid && !inst.all_day {
            // Bring the event into view.
            let top = minutes_of(inst.start) as f32 / 60.0 * self.hour_h;
            if top < self.scroll || top > self.scroll + self.body_height() - 40.0 {
                self.scroll = top - 48.0;
                self.clamp_scroll();
            }
        }
        self.selected = Some((inst.id.clone(), None));
        Task::none()
    }

    // -- settings ---------------------------------------------------------------------

    fn settings(&self) -> Settings {
        Settings {
            days: self.n as u32,
            hour_height: self.hour_h,
            sidebar: self.sidebar,
            view: self.view,
            tasks: self.tasks_open,
        }
    }

    fn save_settings(&mut self) {
        let s = self.settings();
        if s != self.saved {
            if let Some(dir) = &self.data_dir {
                s.save(dir);
            }
            self.saved = s;
        }
    }

    // -- update -----------------------------------------------------------------------

    pub fn update(&mut self, msg: Message) -> Task<Message> {
        let task = self.handle(msg);
        self.rev = self.rev.wrapping_add(1);
        self.save_settings();
        Task::batch([task, self.schedule_uploads()])
    }

    fn handle(&mut self, msg: Message) -> Task<Message> {
        match msg {
            Message::Tick => {
                let now = Utc::now().with_timezone(&self.tz).naive_local();
                let date_changed = now.date() != self.now.date();
                self.now = now;
                if self
                    .toast
                    .as_ref()
                    .is_some_and(|t| t.since.elapsed() >= TOAST_FOR)
                {
                    self.toast = None;
                }
                if date_changed {
                    self.refresh();
                }
            }
            Message::Resized(s) => {
                self.window = s;
                self.refresh();
            }
            Message::Key {
                key,
                modifiers,
                captured,
            } => return self.on_key(key, modifiers, captured),
            Message::ToggleSidebar => {
                self.sidebar = !self.sidebar;
                self.refresh();
            }
            Message::Today => {
                self.selected = None;
                let today = self.now.date();
                self.go_to(today);
                self.refresh();
            }
            Message::Step(dir) => self.step(dir),
            Message::PickView(v) => self.pick_view(v),
            Message::Days(d) => {
                if self.view == View::Grid {
                    self.set_days(self.n as i64 + d as i64, None);
                }
            }
            Message::Hours(up) => {
                if self.view == View::Grid {
                    self.set_hour(
                        if up {
                            self.hour_h * 1.25
                        } else {
                            self.hour_h / 1.25
                        },
                        None,
                    );
                }
            }
            Message::Search(s) => {
                self.search = s;
                self.update_search();
            }
            Message::SearchPick(i) => return self.pick_result(i),
            Message::Shortcuts(open) => self.shortcuts = open,
            Message::NewEvent => return self.new_event(),
            Message::ToggleTasks => {
                self.tasks_open = !self.tasks_open;
                self.refresh();
                if self.tasks_open {
                    return operation::focus(crate::tasks::DRAFT_ID);
                }
            }
            Message::NewTask => return self.new_task(),
            Message::TaskDraft(t) => self.task_draft = t,
            Message::AddTask => self.add_task(),
            Message::TaskDone(id, done) => self.set_done(&id, done),
            Message::OpenTask(id) => return self.open_task(&id),
            Message::ShowDone(on) => self.show_done = on,
            Message::Grid(g) => return self.on_grid(g),
            Message::MiniMonth(d) => self.mini = add_months(self.mini, d),
            Message::MiniPick(d) => {
                self.selected = None;
                if self.view == View::Month {
                    self.month = first_of_month(d);
                }
                self.go_to(d);
                self.refresh();
            }
            Message::ToggleCalendar(id) => {
                let vis = self.store.calendar(&id).is_some_and(|c| c.visible);
                self.store.set_visible(&id, !vis);
                self.refresh();
            }
            Message::Theme(key) => {
                if let Err(e) = self.edit_config(|doc| crate::config::set_theme(doc, &key)) {
                    self.say(e);
                }
            }
            Message::OpenSettings => {
                self.selected = None;
                self.settings_ui = Some(SettingsUi::default());
            }
            Message::Settings(m) => return self.settings_update(m),
            Message::NewCalendar => {
                self.selected = None;
                self.settings_ui = Some(SettingsUi::default());
                return self.settings_update(SetMsg::NewCalendar);
            }
            Message::CalendarMade(m) => return self.calendar_made(*m),
            Message::CalendarDeleted(d) => return self.calendar_deleted(*d),
            Message::ConfigCheck => {
                if self.config_file.changed() {
                    match self.config_file.load(|_| {}) {
                        Ok(c) => {
                            if let Some(p) = c.problems.first() {
                                self.say(format!("config.toml: {p}"));
                            }
                            self.apply_config(c);
                        }
                        Err(e) => self.say(format!("config.toml: {e}")),
                    }
                }
            }
            Message::SyncAll => {
                let ids: Vec<String> = self.accounts.iter().map(|a| a.id.clone()).collect();
                return Task::batch(ids.into_iter().map(|id| self.sync_account(&id)));
            }
            Message::SyncDue(id) => {
                if let Some(a) = self.accounts.iter_mut().find(|a| a.id == id) {
                    a.scheduled = false;
                    return self.sync_account(&id);
                }
            }
            Message::Synced(report) => return self.synced(*report),
            Message::Remind => return self.remind(),
            Message::Notified(text, result) => {
                if let Err(e) = result {
                    eprintln!("icedcal: cannot show a notification: {e}");
                    self.say(text);
                }
            }
            Message::EditSelected => {
                if let Some((id, _)) = self.selected.clone() {
                    return self.edit(&id);
                }
            }
            Message::DeleteSelected => {
                if let Some(inst) = self.selected_instance().cloned() {
                    self.remove(inst);
                }
            }
            Message::DuplicateSelected => {
                if let Some(inst) = self.selected_instance().cloned() {
                    self.selected = None;
                    let msg = if inst.recurring {
                        "Copied as a one-time event"
                    } else {
                        "Copied to the next day"
                    };
                    self.commit(msg, |a| a.duplicate(&inst));
                }
            }
            Message::CloseSelection => self.selected = None,
            Message::Editor(m) => {
                let Some(e) = self.editor.as_mut() else {
                    return Task::none();
                };
                match e.update(m) {
                    Outcome::None => {}
                    Outcome::Save => self.save_editor(),
                    Outcome::Cancel => self.editor = None,
                    Outcome::Delete => {
                        if let Some(inst) = e.target.clone() {
                            self.remove(inst);
                        }
                    }
                }
            }
            Message::ScopeChoice(s) => {
                if let Some(a) = self.scope.as_mut() {
                    a.choice = s;
                }
            }
            Message::ScopeApply => self.choose_scope(),
            Message::ScopeCancel => self.scope = None,
            Message::Undo => self.undo(),
            Message::DismissToast => self.toast = None,
            Message::SnapshotSteps => return crate::snapshot::run_steps(self),
            Message::SnapshotTaken(shot) => return crate::snapshot::save(shot),
        }
        Task::none()
    }

    fn on_grid(&mut self, g: GridMsg) -> Task<Message> {
        match g {
            GridMsg::Select(id, rect) => {
                self.selected = id.map(|i| (i, rect));
                if self.selected.is_none() && !self.search.is_empty() {
                    self.search.clear();
                    self.results.clear();
                }
            }
            GridMsg::Open(id) => return self.edit(&id),
            GridMsg::Create {
                start,
                end,
                all_day,
            } => return self.open_new(start, end, all_day),
            GridMsg::Change { id, start, end } => self.change_time(&id, start, end),
            GridMsg::Scroll(dy) => {
                self.scroll += dy;
                self.clamp_scroll();
            }
            GridMsg::ScrollTo(y) => {
                self.scroll = y;
                self.clamp_scroll();
            }
            GridMsg::HourZoom { dy, anchor } => {
                let floor = self.hour_floor();
                let mut next = snap_hour(self.hour_h * (-dy * 0.003).exp(), floor);
                if next == self.hour_h {
                    next = snap_hour(self.hour_h + if dy < 0.0 { 4.0 } else { -4.0 }, floor);
                }
                self.set_hour(next, Some(anchor));
            }
            GridMsg::DayZoom { dir, day, frac } => {
                self.set_days(self.n as i64 + dir as i64, Some((day, frac)))
            }
            GridMsg::DayClick(d) => self.open_day(d),
            GridMsg::TaskDone(id, done) => return self.handle(Message::TaskDone(id, done)),
            GridMsg::OpenTask(id) => return self.open_task(&id),
            GridMsg::MoreTasks => {
                self.show_done = true;
                if !self.tasks_open {
                    return self.handle(Message::ToggleTasks);
                }
            }
        }
        Task::none()
    }

    fn on_key(&mut self, key: Key, m: keyboard::Modifiers, captured: bool) -> Task<Message> {
        let cmd = m.control() || m.logo();
        if key == Key::Named(Named::Escape) {
            if self.scope.is_some() {
                self.scope = None;
            } else if self.editor.is_some() {
                self.editor = None;
            } else if self.shortcuts {
                self.shortcuts = false;
            } else if self.settings_ui.is_some() {
                return self.settings_update(SetMsg::Escape);
            } else if !self.search.is_empty() {
                self.search.clear();
                self.results.clear();
            } else if !captured {
                self.selected = None;
            }
            return Task::none();
        }
        if cmd && key == Key::Named(Named::Enter) && self.editor.is_some() {
            if let Some(e) = self.editor.as_mut()
                && let Outcome::Save = e.update(EditorMsg::Save)
            {
                self.save_editor();
            }
            return Task::none();
        }
        if let Some(ask) = self.scope.as_mut() {
            let opts: Vec<EditScope> = [
                EditScope::ThisOccurrence,
                EditScope::ThisAndFollowing,
                EditScope::AllOccurrences,
            ]
            .into_iter()
            .filter(|s| ask.allow_this || *s != EditScope::ThisOccurrence)
            .collect();
            let pos = opts.iter().position(|s| *s == ask.choice).unwrap_or(0);
            match key {
                Key::Named(Named::ArrowDown) => ask.choice = opts[(pos + 1).min(opts.len() - 1)],
                Key::Named(Named::ArrowUp) => ask.choice = opts[pos.saturating_sub(1)],
                // A captured Enter is the one that saved the editor from a text field and
                // so opened this dialog; it must not answer it as well.
                Key::Named(Named::Enter) if !captured => self.choose_scope(),
                _ => {}
            }
            return Task::none();
        }
        if captured || self.modal_open() {
            return Task::none();
        }
        if cmd && matches!(&key, Key::Character(c) if c.as_str().eq_ignore_ascii_case("z")) {
            self.undo();
            return Task::none();
        }
        if cmd || m.alt() {
            return Task::none();
        }
        match key.as_ref() {
            Key::Named(Named::ArrowLeft) => self.step(-1),
            Key::Named(Named::ArrowRight) => self.step(1),
            Key::Named(Named::Enter) => {
                if let Some((id, _)) = self.selected.clone() {
                    return self.edit(&id);
                }
            }
            Key::Named(Named::Delete | Named::Backspace) => {
                if let Some(inst) = self.selected_instance().cloned() {
                    self.remove(inst);
                }
            }
            Key::Character(ch) if m.shift() && ch.eq_ignore_ascii_case("t") => {
                return self.handle(Message::ToggleTasks);
            }
            Key::Character(ch) if m.shift() && ch.eq_ignore_ascii_case("n") => {
                if !self.tasks_open {
                    self.tasks_open = true;
                    self.refresh();
                }
                return self.new_task();
            }
            Key::Character(ch) => {
                let ch = ch.to_lowercase();
                match ch.as_str() {
                    "t" => {
                        self.selected = None;
                        let today = self.now.date();
                        self.go_to(today);
                        self.refresh();
                    }
                    "h" => self.step(-1),
                    "l" => self.step(1),
                    "d" => self.pick_view(ViewPick::Day),
                    "w" => self.pick_view(ViewPick::Week),
                    "m" => self.pick_view(ViewPick::Month),
                    "[" => {
                        if self.view == View::Grid {
                            self.set_days(self.n as i64 - 1, None);
                        }
                    }
                    "]" => {
                        if self.view == View::Grid {
                            self.set_days(self.n as i64 + 1, None);
                        }
                    }
                    "+" | "=" => {
                        if self.view == View::Grid {
                            self.set_hour(self.hour_h * 1.25, None);
                        }
                    }
                    "-" | "_" => {
                        if self.view == View::Grid {
                            self.set_hour(self.hour_h / 1.25, None);
                        }
                    }
                    "n" | "c" => return self.new_event(),
                    "/" => return operation::focus(SEARCH_ID),
                    "?" => self.shortcuts = true,
                    "," => {
                        self.selected = None;
                        self.settings_ui = Some(SettingsUi::default());
                    }
                    "\\" => {
                        self.sidebar = !self.sidebar;
                        self.refresh();
                    }
                    "e" => {
                        if let Some((id, _)) = self.selected.clone() {
                            return self.edit(&id);
                        }
                    }
                    d if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() && d != "0" => {
                        self.set_days(d.parse::<i64>().unwrap_or(7), None);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        Task::none()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let events = event::listen_with(|event, status, _window| match event {
            Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) => {
                Some(Message::Key {
                    key,
                    modifiers,
                    captured: status == event::Status::Captured,
                })
            }
            Event::Window(window::Event::Resized(size)) => Some(Message::Resized(size)),
            Event::Window(window::Event::Opened { size, .. }) => Some(Message::Resized(size)),
            _ => None,
        });
        // The now line moves once a minute; the toast needs a finer clock to leave on time.
        let every = if self.toast.is_some() {
            Duration::from_secs(1)
        } else {
            Duration::from_secs(30)
        };
        // config.toml is checked every second, so a theme being written shows as it is saved.
        let config = time::every(Duration::from_secs(1)).map(|_| Message::ConfigCheck);
        let sync = time::every(SYNC_EVERY).map(|_| Message::SyncAll);
        let remind = time::every(REMIND_EVERY).map(|_| Message::Remind);
        Subscription::batch([
            events,
            time::every(every).map(|_| Message::Tick),
            config,
            sync,
            remind,
        ])
    }
}

fn strip_recurrence(item: &mut icedcal_core::Item) {
    item.set_rrule(None);
    item.set_recurrence_id(None);
    let c = item.component_mut();
    c.remove_properties("RDATE");
    c.remove_properties("EXDATE");
    c.remove_properties("EXRULE");
}

/// "Event" or "Task", for what a change says it did.
fn noun(inst: &Instance) -> &'static str {
    if inst.task.is_some() { "Task" } else { "Event" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seed;

    /// Enter in the title saves the editor, and iced then reports the same key press as
    /// a captured one: it must not answer the question that saving has just asked.
    #[test]
    fn enter_in_the_title_leaves_the_scope_question_open() {
        let tz = chrono_tz::UTC;
        let today = Utc::now().date_naive();
        let store = Store::in_memory(seed::calendars(), seed::entries(today, tz));
        let (mut app, _) = App::new(
            store,
            None,
            Settings::default(),
            tz,
            ConfigFile::in_memory(None),
        );
        let enter = |captured| Message::Key {
            key: Key::Named(Named::Enter),
            modifiers: keyboard::Modifiers::default(),
            captured,
        };
        let inst = app
            .instances
            .iter()
            .find(|i| i.recurring && i.task.is_none())
            .cloned()
            .expect("a repeating event in the demo");
        let titles = |app: &App| -> Vec<String> {
            app.instances
                .iter()
                .filter(|i| i.id.entry == inst.id.entry)
                .map(|i| i.title.clone())
                .collect()
        };
        let before = titles(&app);
        assert!(before.len() > 1);

        let _ = app.update(Message::Grid(GridMsg::Select(Some(inst.id.clone()), None)));
        let _ = app.update(Message::EditSelected);
        let _ = app.update(Message::Editor(EditorMsg::Title("Renamed".into())));
        let _ = app.update(Message::Editor(EditorMsg::Save));
        let _ = app.update(enter(true));
        assert!(app.scope.is_some(), "the question is still open");
        assert_eq!(titles(&app), before);

        let _ = app.update(Message::ScopeChoice(EditScope::AllOccurrences));
        let _ = app.update(enter(false));
        assert!(app.scope.is_none());
        assert!(titles(&app).iter().all(|t| t == "Renamed"));
    }
}
