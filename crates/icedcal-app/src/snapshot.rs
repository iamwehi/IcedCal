//! A development aid, in debug builds only: drive the window through a few steps and
//! save a screenshot of it, then quit.
//!
//! ```text
//! ICEDCAL_SNAPSHOT=/tmp/week.png ICEDCAL_SNAPSHOT_STEPS="m" icedcal --demo
//! ```
//!
//! Steps are separated by spaces: a single character is that key; `esc`, `enter`, `del`,
//! `left`, `right` are those keys; `select` selects the first timed event in view;
//! `open` opens it in the editor; `select:TEXT` and `open:TEXT` take the first event
//! whose title starts with TEXT (all-day ones too); `remind` adds a reminder in the
//! editor; `tasks` shows the task list, `task:TEXT` opens the first task whose title
//! starts with TEXT, `done:TEXT` ticks it off, `newtask` and `showdone` do what they say; `theme:N` picks the Nth theme; `settings:TAB` opens
//! Settings at general, accounts or calendars; `newcal` opens the form for a new
//! calendar, `renamecal` and `delcal` rename or ask to delete the first calendar, and
//! `type:TEXT` types into the field in focus; `resize:WxH` resizes the window.
//! `wait:N` holds the screenshot back N ms (say, for an upload).
//! `ICEDCAL_SNAPSHOT_WAIT` (ms, default 1500) delays the steps, e.g. for a first sync.

use std::time::Duration;

use iced::keyboard::{Key, Modifiers, key::Named};
use iced::{Size, Task, window};

use crate::app::{App, Message};

pub fn path() -> Option<String> {
    if cfg!(debug_assertions) {
        std::env::var("ICEDCAL_SNAPSHOT").ok()
    } else {
        None
    }
}

/// The task that starts the run, if one was asked for.
pub fn start() -> Task<Message> {
    if path().is_none() {
        return Task::none();
    }
    // ICEDCAL_SNAPSHOT_WAIT gives a first sync time to finish.
    let wait = std::env::var("ICEDCAL_SNAPSHOT_WAIT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1500);
    Task::perform(tokio::time::sleep(Duration::from_millis(wait)), |_| {
        Message::SnapshotSteps
    })
}

pub fn run_steps(app: &mut App) -> Task<Message> {
    let steps = std::env::var("ICEDCAL_SNAPSHOT_STEPS").unwrap_or_default();
    let mut tasks = Vec::new();
    for step in steps.split_whitespace() {
        let key = |k: Key| Message::Key {
            key: k,
            modifiers: Modifiers::default(),
            captured: false,
        };
        let msg = match step {
            "esc" => key(Key::Named(Named::Escape)),
            "del" => key(Key::Named(Named::Delete)),
            s if s.starts_with("wait:") => {
                let ms = s[5..].parse().unwrap_or(1000);
                tasks.push(
                    Task::perform(tokio::time::sleep(Duration::from_millis(ms)), |_| ()).discard(),
                );
                continue;
            }
            "enter" => key(Key::Named(Named::Enter)),
            "left" => key(Key::Named(Named::ArrowLeft)),
            "right" => key(Key::Named(Named::ArrowRight)),
            "remind" => Message::Editor(crate::editor::EditorMsg::AddReminder),
            "tasks" => Message::ToggleTasks,
            "newtask" => Message::NewTask,
            "showdone" => Message::ShowDone(true),
            s if s.starts_with("task:") || s.starts_with("done:") => {
                let t = s[5..].replace('_', " ");
                let Some(task) = app.tasks.iter().find(|i| i.title.starts_with(t.as_str())) else {
                    continue;
                };
                if s.starts_with("task:") {
                    Message::OpenTask(task.id.clone())
                } else {
                    Message::TaskDone(task.id.clone(), true)
                }
            }
            s if s.starts_with("select") || s.starts_with("open") => {
                let named = s.split_once(':').map(|(_, t)| t.replace('_', " "));
                let found = match &named {
                    Some(t) => app
                        .instances
                        .iter()
                        .find(|i| i.title.starts_with(t.as_str())),
                    None => app
                        .instances
                        .iter()
                        .filter(|i| !i.is_bar() && !i.description.is_empty())
                        .nth(1)
                        .or_else(|| app.instances.iter().find(|i| !i.is_bar())),
                };
                let Some(inst) = found.cloned() else {
                    continue;
                };
                let first = Message::Grid(crate::timegrid::GridMsg::Select(
                    Some(inst.id.clone()),
                    None,
                ));
                tasks.push(app.update(first));
                if step.starts_with("select") {
                    continue;
                }
                Message::EditSelected
            }
            s if s.starts_with("settings:") => {
                use crate::settings_ui::{SetMsg, Tab};
                tasks.push(app.update(Message::OpenSettings));
                let tab = match &s[9..] {
                    "accounts" | "new" => Tab::Accounts,
                    "calendars" => Tab::Calendars,
                    _ => Tab::General,
                };
                tasks.push(app.update(Message::Settings(SetMsg::Tab(tab))));
                if &s[9..] == "new" {
                    tasks.push(app.update(Message::Settings(SetMsg::NewAccount)));
                    tasks.push(app.update(Message::Settings(SetMsg::Url("caldav.example".into()))));
                    tasks.push(app.update(Message::Settings(SetMsg::SaveAccount)));
                }
                if &s[9..] == "calendars" {
                    // Open the colour picker of the first account calendar, if any.
                    let cal = app
                        .store
                        .calendars
                        .iter()
                        .find(|c| c.account.is_some())
                        .or(app.store.calendars.first());
                    if let Some(id) = cal.map(|c| c.id.clone()) {
                        tasks.push(app.update(Message::Settings(SetMsg::ColorOpen(id))));
                    }
                }
                continue;
            }
            "newcal" => Message::NewCalendar,
            "renamecal" | "delcal" => {
                use crate::settings_ui::{SetMsg, Tab};
                let Some(id) = app.store.calendars.first().map(|c| c.id.clone()) else {
                    continue;
                };
                if app.settings_ui.is_none() {
                    tasks.push(app.update(Message::OpenSettings));
                }
                tasks.push(app.update(Message::Settings(SetMsg::Tab(Tab::Calendars))));
                Message::Settings(if step == "renamecal" {
                    SetMsg::Rename(id)
                } else {
                    SetMsg::AskDelete(Some(id))
                })
            }
            s if s.starts_with("type:") => {
                use crate::settings_ui::SetMsg;
                let text = s[5..].replace('_', " ");
                Message::Settings(if app.settings_ui.as_ref().is_some_and(|u| u.renaming()) {
                    SetMsg::RenameText(text)
                } else {
                    SetMsg::CalName(text)
                })
            }
            s if s.starts_with("theme:") => {
                let i: usize = s[6..].parse().unwrap_or(0);
                let options = app.config.theme_options();
                Message::Theme(options[i % options.len()].key.clone())
            }
            s if s.starts_with("resize:") => {
                let (w, h) = s[7..].split_once('x').unwrap_or(("1440", "900"));
                let size = Size::new(w.parse().unwrap_or(1440.0), h.parse().unwrap_or(900.0));
                tasks.push(window::latest().and_then(move |id| window::resize(id, size)));
                Message::Resized(size)
            }
            s => key(Key::Character(s.into())),
        };
        tasks.push(app.update(msg));
    }
    tasks.push(Task::perform(tokio::time::sleep(Duration::from_millis(800)), |_| ()).discard());
    Task::batch(tasks).chain(
        window::latest()
            .and_then(window::screenshot)
            .map(Message::SnapshotTaken),
    )
}

pub fn save(shot: window::Screenshot) -> Task<Message> {
    if let Some(path) = path() {
        let png = encode_png(shot.size.width, shot.size.height, &shot.rgba);
        if let Err(e) = std::fs::write(&path, png) {
            eprintln!("icedcal: snapshot: {e}");
        }
    }
    iced::exit()
}

/// A plain RGBA PNG with stored (uncompressed) deflate blocks.
fn encode_png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity((w as usize * 4 + 1) * h as usize);
    for y in 0..h as usize {
        raw.push(0);
        raw.extend_from_slice(&rgba[y * w as usize * 4..(y + 1) * w as usize * 4]);
    }
    let mut z = vec![0x78, 0x01];
    let mut chunks = raw.chunks(65535).peekable();
    while let Some(chunk) = chunks.next() {
        z.push(if chunks.peek().is_none() { 1 } else { 0 });
        let len = chunk.len() as u16;
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(chunk);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());

    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut chunk = |kind: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc32(&body).to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}
